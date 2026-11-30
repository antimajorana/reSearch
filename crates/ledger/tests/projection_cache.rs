use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::thread;

use ledger::{fold_events, Event, Ledger, ProjectionCache, SessionProjection};
use serde_json::{json, Value};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(prefix: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "re-search-h3-ledger-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TraceProjection {
    applied_seqs: Vec<u64>,
    kinds_and_values: Vec<(u64, String, Option<i64>)>,
    last_seq: u64,
}

impl SessionProjection for TraceProjection {
    fn empty() -> Self {
        Self {
            applied_seqs: Vec::new(),
            kinds_and_values: Vec::new(),
            last_seq: 0,
        }
    }

    fn apply(&mut self, event: &Event) {
        self.applied_seqs.push(event.seq);
        let v = event.payload.get("n").and_then(Value::as_i64);
        self.kinds_and_values.push((event.seq, event.kind.clone(), v));
        self.last_seq = event.seq;
    }
}

#[test]
fn session_head_and_read_session_after_match_slice() {
    let dir = TempDirGuard::new("head-after");
    let ledger = Ledger::open_readwrite(&dir.path).unwrap();

    assert_eq!(ledger.session_head("s1").unwrap(), None);
    assert!(ledger.read_session_after("s1", 0).unwrap().is_empty());

    let mut seqs = Vec::new();
    for i in 1..=6u64 {
        let seq = ledger
            .append("s1", "note", 1, &json!({ "n": i as i64 }))
            .unwrap();
        seqs.push(seq);
    }
    assert_eq!(seqs, vec![1, 2, 3, 4, 5, 6]);
    ledger.append("s2", "note", 1, &json!({ "n": 99 })).unwrap();

    let full = ledger.read_session("s1").unwrap();
    assert_eq!(full.len(), 6);

    let head = ledger.session_head("s1").unwrap().unwrap();
    assert_eq!(head.0, 6);
    assert_eq!(head.1, full.last().unwrap().event_hash);

    assert_eq!(ledger.read_session_after("s1", 0).unwrap(), full);
    assert_eq!(ledger.read_session_after("s1", 3).unwrap(), full[3..]);
    assert!(ledger.read_session_after("s1", 6).unwrap().is_empty());
    assert!(ledger.read_session_after("s1", u64::MAX).unwrap().is_empty());
}

#[test]
fn projection_cache_prefix_equivalence_and_incremental_stats() {
    let dir = TempDirGuard::new("prefix-eq");
    let ledger = Ledger::open_readwrite(&dir.path).unwrap();
    let cache: ProjectionCache<TraceProjection> = ProjectionCache::new();

    // Empty session returns empty and does not populate entries.
    assert_eq!(
        cache.get_or_update(&ledger, "s1").unwrap(),
        TraceProjection::empty()
    );
    assert_eq!(cache.stats().empty_hits, 1);
    assert_eq!(cache.len(), 0);

    for i in 1..=15u64 {
        ledger
            .append("s1", &format!("ev.{i}"), 1, &json!({ "n": (i * 10) as i64 }))
            .unwrap();
        let ro = Ledger::open_readonly(&dir.path).unwrap().unwrap();
        let cached = cache.get_or_update(&ro, "s1").unwrap();
        let expected: TraceProjection = fold_events(&ro.read_session("s1").unwrap());
        assert_eq!(cached, expected, "mismatch after appending seq {i}");

        // Immediate steady-state poll hits cache in O(1).
        let cached_again = cache.get_or_update(&ro, "s1").unwrap();
        assert_eq!(cached_again, expected);
    }

    let stats = cache.stats();
    assert_eq!(stats.rebuilds, 1);
    assert_eq!(stats.incremental_updates, 14);
    assert_eq!(stats.hits, 15);
}

#[test]
fn projection_cache_rebuilds_on_truncation_same_len_replacement_and_prev_hash_mismatch() {
    let dir_a = TempDirGuard::new("replace-a");
    let dir_b = TempDirGuard::new("replace-b");

    // 1. Same-length different-hash replacement.
    {
        let la = Ledger::open_readwrite(&dir_a.path).unwrap();
        for i in 1..=5 {
            la.append("s1", "note", 1, &json!({ "n": i })).unwrap();
        }
    }
    let cache: ProjectionCache<TraceProjection> = ProjectionCache::new();
    {
        let ro_a = Ledger::open_readonly(&dir_a.path).unwrap().unwrap();
        let p = cache.get_or_update(&ro_a, "s1").unwrap();
        assert_eq!(p.last_seq, 5);
        assert_eq!(p.kinds_and_values[0].2, Some(1));
    }

    {
        let lb = Ledger::open_readwrite(&dir_b.path).unwrap();
        for i in 1..=5 {
            lb.append("s1", "note", 1, &json!({ "n": i + 100 })).unwrap();
        }
    }
    let db_a = dir_a.path.join("ledger.db");
    let db_b = dir_b.path.join("ledger.db");
    std::fs::copy(&db_b, &db_a).unwrap();
    let _ = std::fs::remove_file(dir_a.path.join("ledger.db-wal"));
    let _ = std::fs::remove_file(dir_a.path.join("ledger.db-shm"));

    {
        let ro_a = Ledger::open_readonly(&dir_a.path).unwrap().unwrap();
        let rebuilt = cache.get_or_update(&ro_a, "s1").unwrap();
        let expected: TraceProjection = fold_events(&ro_a.read_session("s1").unwrap());
        assert_eq!(rebuilt, expected);
        assert_eq!(rebuilt.kinds_and_values[0].2, Some(101));
    }
    assert_eq!(cache.stats().rebuilds, 2);

    // 2. Truncated DB replacement (head_seq < cached last_seq).
    let dir_trunc = TempDirGuard::new("replace-trunc");
    {
        let lt = Ledger::open_readwrite(&dir_trunc.path).unwrap();
        for i in 1..=2 {
            lt.append("s1", "note", 1, &json!({ "n": i + 200 })).unwrap();
        }
    }
    std::fs::copy(dir_trunc.path.join("ledger.db"), &db_a).unwrap();
    let _ = std::fs::remove_file(dir_a.path.join("ledger.db-wal"));
    let _ = std::fs::remove_file(dir_a.path.join("ledger.db-shm"));

    {
        let ro_a = Ledger::open_readonly(&dir_a.path).unwrap().unwrap();
        let rebuilt = cache.get_or_update(&ro_a, "s1").unwrap();
        assert_eq!(rebuilt.last_seq, 2);
        assert_eq!(rebuilt.kinds_and_values[0].2, Some(201));
    }
    assert_eq!(cache.stats().rebuilds, 3);

    // 3. Replaced earlier prefix + longer tail (head_seq > cached last_seq, prev_hash mismatch).
    let dir_div = TempDirGuard::new("replace-div");
    {
        let ld = Ledger::open_readwrite(&dir_div.path).unwrap();
        for i in 1..=6 {
            ld.append("s1", "note", 1, &json!({ "n": i + 300 })).unwrap();
        }
    }
    std::fs::copy(dir_div.path.join("ledger.db"), &db_a).unwrap();
    let _ = std::fs::remove_file(dir_a.path.join("ledger.db-wal"));
    let _ = std::fs::remove_file(dir_a.path.join("ledger.db-shm"));

    {
        let ro_a = Ledger::open_readonly(&dir_a.path).unwrap().unwrap();
        let rebuilt = cache.get_or_update(&ro_a, "s1").unwrap();
        let expected: TraceProjection = fold_events(&ro_a.read_session("s1").unwrap());
        assert_eq!(rebuilt, expected);
        assert_eq!(rebuilt.kinds_and_values[0].2, Some(301));
    }
    assert_eq!(cache.stats().rebuilds, 4);
}

#[test]
fn legacy_unchained_ledger_translates_and_never_serves_stale_cache() {
    let dir = TempDirGuard::new("legacy-unchained");
    let db_path = dir.path.join("ledger.db");
    {
        let conn = rusqlite::Connection::open(&db_path).unwrap();
        conn.execute_batch(
            "CREATE TABLE event (
                session TEXT NOT NULL,
                seq INTEGER NOT NULL,
                ts_ms INTEGER NOT NULL,
                kind TEXT NOT NULL,
                schema_version INTEGER NOT NULL,
                payload TEXT NOT NULL,
                PRIMARY KEY (session, seq)
            );",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO event (session, seq, ts_ms, kind, schema_version, payload)
             VALUES ('s1', 1, 1000, 'model.response', 0, '{\"input_tokens\": 12}')",
            [],
        )
        .unwrap();
    }

    let cache: ProjectionCache<TraceProjection> = ProjectionCache::new();
    let ro = Ledger::open_readonly(&dir.path).unwrap().unwrap();
    assert_eq!(ro.session_head("s1").unwrap(), Some((1, String::new())));

    let after0 = ro.read_session_after("s1", 0).unwrap();
    assert_eq!(after0.len(), 1);
    assert_eq!(after0[0].schema_version, 1);
    assert_eq!(after0[0].payload["input_tokens"], 12);
    assert!(after0[0].event_hash.is_empty());

    let p1 = cache.get_or_update(&ro, "s1").unwrap();
    let p2 = cache.get_or_update(&ro, "s1").unwrap();
    assert_eq!(p1, p2);
    // Legacy unchained must rebuild every time and never trust empty hashes as hits.
    assert_eq!(cache.stats().rebuilds, 2);
    assert_eq!(cache.stats().hits, 0);
    assert_eq!(cache.len(), 0);
}

#[test]
fn projection_cache_respects_lru_capacity_and_concurrent_readers() {
    let dir = TempDirGuard::new("lru-conc");
    let ledger = Ledger::open_readwrite(&dir.path).unwrap();
    for s in ["s1", "s2", "s3"] {
        for i in 1..=4 {
            ledger.append(s, "note", 1, &json!({ "n": i })).unwrap();
        }
    }

    let lru_cache: ProjectionCache<TraceProjection> = ProjectionCache::with_capacity(2);
    lru_cache.get_or_update(&ledger, "s1").unwrap();
    lru_cache.get_or_update(&ledger, "s2").unwrap();
    // Touch s1 so s2 becomes least recently used.
    lru_cache.get_or_update(&ledger, "s1").unwrap();
    lru_cache.get_or_update(&ledger, "s3").unwrap();
    assert_eq!(lru_cache.len(), 2);

    let hits_before = lru_cache.stats().hits;
    lru_cache.get_or_update(&ledger, "s1").unwrap();
    assert_eq!(lru_cache.stats().hits, hits_before + 1);
    let rebuilds_before = lru_cache.stats().rebuilds;
    lru_cache.get_or_update(&ledger, "s2").unwrap();
    assert_eq!(lru_cache.stats().rebuilds, rebuilds_before + 1);

    let shared = Arc::new(ProjectionCache::<TraceProjection>::new());
    let expected = fold_events::<TraceProjection>(&ledger.read_session("s1").unwrap());
    let handles: Vec<_> = (0..6)
        .map(|_| {
            let path = dir.path.clone();
            let cache = Arc::clone(&shared);
            let exp = expected.clone();
            thread::spawn(move || {
                let ro = Ledger::open_readonly(&path).unwrap().unwrap();
                for _ in 0..10 {
                    let got = cache.get_or_update(&ro, "s1").unwrap();
                    assert_eq!(got, exp);
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
}

#[test]
fn projection_cache_rebuilds_on_sparse_seq_gap() {
    let dir = TempDirGuard::new("sparse-seq-gap");
    let ledger = Ledger::open_readwrite(&dir.path).unwrap();
    ledger.append("s1", "note", 1, &json!({ "n": 1 })).unwrap();
    ledger.append("s1", "note", 1, &json!({ "n": 2 })).unwrap();
    let (_, head_hash_2) = ledger.session_head("s1").unwrap().unwrap();

    let cache: ProjectionCache<TraceProjection> = ProjectionCache::new();
    let p1 = cache.get_or_update(&ledger, "s1").unwrap();
    assert_eq!(p1.applied_seqs, vec![1, 2]);
    assert_eq!(cache.stats().rebuilds, 1);

    // Simulate a sparse-seq DB where a triggerless DB jumped seq 2 -> seq 4.
    drop(ledger);
    {
        let conn = rusqlite::Connection::open(dir.path.join("ledger.db")).unwrap();
        conn.execute("DROP TRIGGER IF EXISTS event_insert_guard", [])
            .unwrap();
        let fake_hash = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        conn.execute(
            "INSERT INTO event (session, seq, ts_ms, kind, schema_version, payload, prev_hash, event_hash)
             VALUES ('s1', 4, 3000, 'note', 1, '{\"n\":4}', ?1, ?2)",
            rusqlite::params![head_hash_2, fake_hash],
        )
        .unwrap();
    }

    let ro = Ledger::open_readonly(&dir.path).unwrap().unwrap();
    let rebuilt = cache.get_or_update(&ro, "s1").unwrap();
    assert_eq!(rebuilt.applied_seqs, vec![1, 2, 4]);
    assert_eq!(rebuilt.last_seq, 4);
    assert_eq!(cache.stats().rebuilds, 2);
    assert_eq!(cache.stats().incremental_updates, 0);
}

#[test]
fn projection_cache_concurrent_writer_never_returns_torn_prefix() {
    use std::sync::atomic::AtomicBool;

    let dir = TempDirGuard::new("concurrent-writer");
    let writer_ledger = Ledger::open_readwrite(&dir.path).unwrap();
    writer_ledger
        .append("s1", "note", 1, &json!({ "n": 1 }))
        .unwrap();

    let shared = Arc::new(ProjectionCache::<TraceProjection>::new());
    let done = Arc::new(AtomicBool::new(false));
    let reader_path = dir.path.clone();

    let readers: Vec<_> = (0..3)
        .map(|_| {
            let p = reader_path.clone();
            let cache = Arc::clone(&shared);
            let done_flag = Arc::clone(&done);
            thread::spawn(move || {
                let ro = Ledger::open_readonly(&p).unwrap().unwrap();
                let mut prev_len = 0usize;
                while !done_flag.load(Ordering::Acquire) {
                    let got = cache.get_or_update(&ro, "s1").unwrap();
                    let expected_seqs: Vec<u64> = (1..=got.applied_seqs.len() as u64).collect();
                    assert_eq!(got.applied_seqs, expected_seqs, "torn prefix observed!");
                    assert!(
                        got.applied_seqs.len() >= prev_len,
                        "cache regressed from {prev_len} to {}",
                        got.applied_seqs.len()
                    );
                    prev_len = got.applied_seqs.len();
                    thread::yield_now();
                }
                cache.get_or_update(&ro, "s1").unwrap()
            })
        })
        .collect();

    for step in 1..=20i64 {
        writer_ledger
            .append("s1", "note", 1, &json!({ "n": step * 2 }))
            .unwrap();
        writer_ledger
            .append("s1", "note", 1, &json!({ "n": step * 2 + 1 }))
            .unwrap();
        thread::yield_now();
    }
    done.store(true, Ordering::Release);

    let full = fold_events::<TraceProjection>(&writer_ledger.read_session("s1").unwrap());
    assert_eq!(full.applied_seqs.len(), 41);
    for h in readers {
        let final_proj = h.join().unwrap();
        assert_eq!(final_proj, full);
    }
}
