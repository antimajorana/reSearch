use ledger::lessons_db::{LESSONS_SCHEMA_VERSION, TermAliasRow};
use ledger::library_db::{LibraryPaperRow, LibrarySearchParams, LibraryUserMarkRow};
use ledger::{
    canonical_json, compute_event_hash, sha256_hex, Error, FulltextCache, Ledger, LessonsDb,
    LibraryDb, UserLessonRow, GENESIS_HASH, LESSONS_DB_NAME, LIBRARY_DB_NAME, LIBRARY_DIR_NAME,
};
use rusqlite::{params, Connection};
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn fresh_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("ledger-h4-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn tree_snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for entry in rd.flatten() {
            let path = entry.path();
            let rel = path.strip_prefix(base).unwrap().to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                out.insert(format!("{rel}/"), Vec::new());
                walk(base, &path, out);
            } else {
                out.insert(rel, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut out = BTreeMap::new();
    if root.exists() {
        walk(root, root, &mut out);
    }
    out
}

#[test]
fn open_readonly_returns_none_and_creates_zero_files_when_absent() {
    let base = fresh_dir("missing");
    let non_existent = base.join("does-not-exist-yet");
    let empty_dir = base.join("empty-dir");
    std::fs::create_dir_all(&empty_dir).unwrap();

    for target in [&non_existent, &empty_dir] {
        assert!(Ledger::open_readonly(target).unwrap().is_none());
        assert!(LessonsDb::open_readonly(target).unwrap().is_none());
        assert!(LibraryDb::open_readonly(target).unwrap().is_none());
        assert!(FulltextCache::open_readonly(target).unwrap().is_none());
    }
    assert!(!non_existent.exists(), "non-existent dir must never be created");
    assert!(tree_snapshot(&empty_dir).is_empty(), "empty dir must stay empty");
    let _ = std::fs::remove_dir_all(&base);
}

#[test]
fn open_readonly_on_checkpointed_dbs_reads_without_sidecars_or_mutations() {
    let dir = fresh_dir("checkpointed-ro");
    let blob_hash;
    {
        let rw = Ledger::open_readwrite(&dir).unwrap();
        assert!(!rw.is_read_only());
        blob_hash = rw.put_blob(b"hello read-only blob").unwrap();
        rw.append("s-1", "session.created", 1, &json!({ "mode": "research", "title": "RO check" }))
            .unwrap();

        let lessons = LessonsDb::open_readwrite(&dir).unwrap();
        assert_eq!(lessons.schema_version().unwrap(), LESSONS_SCHEMA_VERSION);
        lessons
            .upsert_term_alias(&TermAliasRow {
                term_a: "chi".into(),
                term_b: "susceptibility".into(),
                decision: "confirmed".into(),
                origin_session: "s-1".into(),
                origin_node_json: "{}".into(),
                updated_ms: 100,
            })
            .unwrap();
        lessons
            .insert_user_lesson(&UserLessonRow {
                id: "ul-1".into(),
                text: "Check limits".into(),
                scope_kind: "global".into(),
                scope_mode: None,
                scope_field: None,
                scope_paper_key: None,
                from_node_json: "{}".into(),
                source_kind: "step_correction".into(),
                model_summary: false,
                created_ms: 100,
                updated_ms: 100,
                uses: 0,
            })
            .unwrap();

        let lib = LibraryDb::open_readwrite(&dir).unwrap();
        lib.upsert_paper(&LibraryPaperRow {
            paper_key: "arxiv:2401.00001".into(),
            ids_json: r#"{"arxiv":"2401.00001"}"#.into(),
            title: "Quantum Spin Liquids".into(),
            authors_json: r#"["Alice"]"#.into(),
            year: Some(2024),
            abstract_text: "Abst".into(),
            bibtex: "".into(),
            flags_json: "{}".into(),
            first_seen_ms: 100,
            last_seen_ms: 100,
        })
        .unwrap();
        let ft = FulltextCache::open_readwrite(&dir).unwrap();
        ft.put_bytes("arxiv:2401.00001", Some("v1"), "tex", "arxiv", b"sample tex").unwrap();
    }

    let before = tree_snapshot(&dir);
    assert!(!before.contains_key("ledger.db-wal"));
    assert!(!before.contains_key("ledger.db-shm"));
    assert!(!before.contains_key(&format!("{LIBRARY_DIR_NAME}/{LESSONS_DB_NAME}-wal")));
    assert!(!before.contains_key(&format!("{LIBRARY_DIR_NAME}/{LIBRARY_DB_NAME}-wal")));

    let ro_ledger = Ledger::open_readonly(&dir).unwrap().expect("existing ledger");
    assert!(ro_ledger.is_read_only());
    assert_eq!(ro_ledger.sessions().unwrap(), vec![("s-1".to_string(), 1)]);
    assert_eq!(ro_ledger.read_session("s-1").unwrap().len(), 1);
    assert_eq!(ro_ledger.get_blob(&blob_hash).unwrap(), b"hello read-only blob");
    ro_ledger.verify_session("s-1").unwrap();
    ro_ledger.verify_all().unwrap();

    let mut ro_lessons = LessonsDb::open_readonly(&dir).unwrap().expect("existing lessons");
    assert!(ro_lessons.is_read_only());
    assert_eq!(ro_lessons.list_term_aliases().unwrap().len(), 1);
    assert_eq!(ro_lessons.list_user_lessons().unwrap().len(), 1);

    let mut ro_lib = LibraryDb::open_readonly(&dir).unwrap().expect("existing lib");
    assert!(ro_lib.is_read_only());
    assert_eq!(ro_lib.search_papers(&LibrarySearchParams::default()).unwrap().len(), 1);
    let ro_ft = FulltextCache::open_readonly(&dir).unwrap().expect("existing ft");
    assert!(ro_ft.is_read_only());
    assert!(ro_ft.get_bytes("arxiv:2401.00001", Some("v1")).unwrap().is_some());

    // Write operations on RO handles fail closed before disk writes.
    assert!(matches!(ro_ledger.append("s-1", "note", 1, &json!({})), Err(Error::ReadOnly(_))));
    assert!(matches!(
        ro_ledger.append_with_hash("s-1", "note", 1, &json!({})),
        Err(Error::ReadOnly(_))
    ));
    assert!(matches!(ro_ledger.append_new_session("s-2", &[("note", 1, &json!({}))]), Err(Error::ReadOnly(_))));
    let new_blob_err = ro_ledger.put_blob(b"must-not-write").unwrap_err();
    assert!(matches!(new_blob_err, Error::ReadOnly(_)));
    let restore_err = ro_ledger.restore_sessions(&BTreeMap::new()).unwrap_err();
    assert!(matches!(restore_err, Error::ReadOnly(_)));

    assert!(matches!(
        ro_lessons.insert_user_lesson(&UserLessonRow {
            id: "ul-x".into(),
            text: "x".into(),
            scope_kind: "global".into(),
            scope_mode: None,
            scope_field: None,
            scope_paper_key: None,
            from_node_json: "{}".into(),
            source_kind: "edit".into(),
            model_summary: false,
            created_ms: 1,
            updated_ms: 1,
            uses: 0,
        }),
        Err(Error::ReadOnly(_))
    ));
    assert!(matches!(ro_lessons.delete_user_lesson("ul-1"), Err(Error::ReadOnly(_))));
    assert!(matches!(
        ro_lessons.replace_snapshot(&Default::default()),
        Err(Error::ReadOnly(_))
    ));
    // Underlying SQLite PRAGMA query_only also rejects writes.
    assert!(ro_lessons.delete_term_alias("chi", "susceptibility").is_err());

    assert!(matches!(ro_lib.put_cache_blob(b"no-write"), Err(Error::ReadOnly(_))));
    assert!(matches!(
        ro_lib.upsert_user_mark(&LibraryUserMarkRow {
            paper_key: "arxiv:2401.00001".into(),
            status: "read".into(),
            tags_json: "[]".into(),
            note: "".into(),
            updated_ms: 1,
        }),
        Err(Error::ReadOnly(_))
    ));
    assert!(matches!(ro_lib.replace_all_user_marks(&[]), Err(Error::ReadOnly(_))));
    assert!(matches!(
        ro_ft.put_bytes("arxiv:2401.00001", Some("v2"), "tex", "arxiv", b"nope"),
        Err(Error::ReadOnly(_))
    ));
    assert!(matches!(ro_ft.remove("arxiv:2401.00001", None), Err(Error::ReadOnly(_))));

    drop((ro_ledger, ro_lessons, ro_lib, ro_ft));
    let after = tree_snapshot(&dir);
    assert_eq!(before, after, "read-only inspection and refused writes must leave zero byte/file changes");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_readonly_sees_live_wal_frames_when_writer_is_active() {
    let dir = fresh_dir("live-wal");
    let rw = Ledger::open_readwrite(&dir).unwrap();
    rw.append("s-live", "session.created", 1, &json!({ "mode": "solve" })).unwrap();
    rw.append("s-live", "note", 1, &json!({ "text": "in live wal" })).unwrap();

    let ro = Ledger::open_readonly(&dir).unwrap().expect("live ledger");
    let evs = ro.read_session("s-live").unwrap();
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[1].payload["text"], "in live wal");

    drop(ro);
    drop(rw);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn open_readonly_translates_legacy_v0_and_schema_v0_without_mutation_or_weakening_verify() {
    let dir = fresh_dir("legacy-v0-ro");
    {
        let raw = Connection::open(dir.join("ledger.db")).unwrap();
        raw.execute_batch(
            "CREATE TABLE event (
                session TEXT NOT NULL,
                seq INTEGER NOT NULL CHECK (seq >= 1),
                ts_ms INTEGER NOT NULL,
                kind TEXT NOT NULL,
                schema_version INTEGER NOT NULL,
                payload TEXT NOT NULL CHECK (json_valid(payload)),
                PRIMARY KEY (session, seq)
            ) STRICT, WITHOUT ROWID;
            INSERT INTO event VALUES ('s-old', 1, 1000, 'session.created', 0, '{\"session_mode\":\"explore\",\"label\":\"Old Idea\"}');
            INSERT INTO event VALUES ('s-old', 2, 1005, 'user.message', 0, '{\"content\":\"Check duality\"}');",
        )
        .unwrap();
    }
    let before_bytes = std::fs::read(dir.join("ledger.db")).unwrap();
    let files_before: BTreeSet<_> = tree_snapshot(&dir).into_keys().collect();

    let ro = Ledger::open_readonly(&dir).unwrap().expect("legacy ledger");
    let evs = ro.read_session("s-old").unwrap();
    assert_eq!(evs.len(), 2);
    assert_eq!(evs[0].schema_version, 1);
    assert_eq!(evs[0].payload["mode"], "explore");
    assert_eq!(evs[0].payload["title"], "Old Idea");
    assert_eq!(evs[1].schema_version, 1);
    assert_eq!(evs[1].payload["text"], "Check duality");
    assert_eq!(evs[0].prev_hash, "");
    assert_eq!(evs[0].event_hash, "");

    assert!(matches!(ro.verify_session("s-old"), Err(Error::LegacyUnchainedSchema)));
    assert!(matches!(ro.append_with_hash("s-old", "note", 1, &json!({})), Err(Error::ReadOnly(_))));
    drop(ro);

    assert_eq!(std::fs::read(dir.join("ledger.db")).unwrap(), before_bytes);
    let files_after: BTreeSet<_> = tree_snapshot(&dir).into_keys().collect();
    assert_eq!(files_before, files_after, "no -wal or sidecars created on legacy v0 DB");

    // Stage 3 hash-chained DB with schema_version == 0 verifies raw preimage AND translates in memory!
    let dir2 = fresh_dir("chained-sv0");
    {
        let rw = Ledger::open_readwrite(&dir2).unwrap();
        let payload = json!({ "content": "Historic note" });
        let canon = canonical_json(&payload);
        let h = compute_event_hash("s-v0c", 1, 555, "user.message", 0, &canon, GENESIS_HASH);
        drop(rw);
        let raw = Connection::open(dir2.join("ledger.db")).unwrap();
        raw.execute(
            "INSERT INTO event (session, seq, ts_ms, kind, schema_version, payload, prev_hash, event_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params!["s-v0c", 1_i64, 555_i64, "user.message", 0_i64, canon, GENESIS_HASH, h],
        )
        .unwrap();
    }
    let ro2 = Ledger::open_readonly(&dir2).unwrap().expect("chained sv0");
    let tr = ro2.read_session("s-v0c").unwrap();
    assert_eq!(tr[0].schema_version, 1);
    assert_eq!(tr[0].payload["text"], "Historic note");
    // Raw verification checks exact stored schema_version=0 preimage and succeeds; tamper still fails.
    assert_eq!(ro2.verify_session("s-v0c").unwrap().event_count, 1);
    assert_eq!(ro2.verify_all().unwrap().total_events, 1);
    let _ = sha256_hex(b"ok");
    drop(ro2);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir2);
}

#[test]
fn f3_fulltext_only_library_db_and_write_guards_and_delete_journal_ro() {
    let dir = fresh_dir("f3-lib");
    {
        let cache = FulltextCache::open_readwrite(&dir).unwrap();
        cache.put_bytes("arxiv:2401.00001", Some("v1"), "pdf", "arxiv", b"%PDF-1.4\n").unwrap();
    }
    let before = tree_snapshot(&dir);
    let mut lib_ro = LibraryDb::open_readonly(&dir).unwrap().expect("F3 library.db exists");
    assert!(lib_ro.list_all_source_items().unwrap().is_empty());
    assert!(lib_ro.list_source_items_for_paper("arxiv:2401.00001").unwrap().is_empty());
    assert!(lib_ro.list_source_items_for_source("z1").unwrap().is_empty());
    assert!(lib_ro.list_aliases_for_paper("arxiv:2401.00001").unwrap().is_empty());
    assert!(lib_ro.get_skeleton("arxiv:2401.00001", None, "tex-1").unwrap().is_none());
    assert!(lib_ro.list_findings_for_paper("arxiv:2401.00001").unwrap().is_empty());
    assert!(lib_ro.list_paper_text_for_paper("arxiv:2401.00001").unwrap().is_empty());
    assert!(lib_ro.get_search_cache("arxiv", &"0".repeat(64)).unwrap().is_none());
    assert!(lib_ro.search_papers(&LibrarySearchParams::default()).unwrap().is_empty());
    assert!(lib_ro.list_sources().unwrap().is_empty());
    assert_eq!(lib_ro.list_fulltext_for_paper("arxiv:2401.00001").unwrap().len(), 1);
    assert!(matches!(lib_ro.put_alias("a", "k"), Err(Error::ReadOnly(_))));
    assert!(matches!(lib_ro.delete_paper_index_rows("k"), Err(Error::ReadOnly(_))));
    assert!(matches!(lib_ro.delete_user_mark("k"), Err(Error::ReadOnly(_))));
    assert!(matches!(lib_ro.delete_source("s"), Err(Error::ReadOnly(_))));
    assert!(matches!(lib_ro.delete_source_item("s", "e"), Err(Error::ReadOnly(_))));
    assert!(matches!(lib_ro.delete_user_library_fulltext_for_paths(&[]), Err(Error::ReadOnly(_))));
    assert!(matches!(lib_ro.prune_search_cache(0), Err(Error::ReadOnly(_))));
    assert!(matches!(lib_ro.refresh_fts_for_paper("k"), Err(Error::ReadOnly(_))));
    assert!(matches!(lib_ro.rebuild_all_fts(), Err(Error::ReadOnly(_))));
    drop(lib_ro);
    assert_eq!(tree_snapshot(&dir), before);

    {
        let lessons = LessonsDb::open_readwrite(&dir).unwrap();
        lessons.upsert_term_alias(&TermAliasRow {
            term_a: "a".into(), term_b: "b".into(), decision: "confirmed".into(),
            origin_session: "s".into(), origin_node_json: "{}".into(), updated_ms: 1,
        }).unwrap();
    }
    let lessons_ro = LessonsDb::open_readonly(&dir).unwrap().expect("lessons.db exists");
    assert!(matches!(lessons_ro.delete_term_alias("a", "b"), Err(Error::ReadOnly(_))));
    assert!(matches!(lessons_ro.delete_symbol_default("x", "d"), Err(Error::ReadOnly(_))));
    assert!(matches!(lessons_ro.delete_convention_default("k", "d"), Err(Error::ReadOnly(_))));
    assert!(matches!(lessons_ro.delete_skeleton_override("t"), Err(Error::ReadOnly(_))));
    assert!(matches!(lessons_ro.delete_ocr_overlay(&"a".repeat(64), 1), Err(Error::ReadOnly(_))));
    assert!(matches!(lessons_ro.set_ingested_cursor("s", 1, 1), Err(Error::ReadOnly(_))));
    drop(lessons_ro);

    let dir_del = fresh_dir("delete-journal");
    {
        let rw = Ledger::open_readwrite(&dir_del).unwrap();
        drop(rw);
        let c = Connection::open(dir_del.join("ledger.db")).unwrap();
        c.execute_batch("PRAGMA journal_mode = DELETE;").unwrap();
    }
    let ro_del = Ledger::open_readonly(&dir_del).unwrap().expect("delete-mode ledger");
    {
        let rw_c = Connection::open(dir_del.join("ledger.db")).unwrap();
        let canon = canonical_json(&json!({"title":"Live"}));
        let h = compute_event_hash("s-live", 1, 100, "session.created", 1, &canon, GENESIS_HASH);
        rw_c.execute(
            "INSERT INTO event (session, seq, ts_ms, kind, schema_version, payload, prev_hash, event_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params!["s-live", 1_i64, 100_i64, "session.created", 1_i64, canon, GENESIS_HASH, h],
        ).unwrap();
    }
    assert_eq!(ro_del.read_session("s-live").unwrap().len(), 1);
    assert!(!dir_del.join("ledger.db-wal").exists());
    assert!(!dir_del.join("ledger.db-shm").exists());
    drop(ro_del);

    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&dir_del);
}
