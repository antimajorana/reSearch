//! Strict read-only SQLite open helpers for `Ledger`, `LessonsDb`, `LibraryDb`,
//! and `FulltextCache` (`H4`).
//!
//! Guarantees zero filesystem creation or mutation (`mkdir`, `ledger.db`, `lessons.db`,
//! `library.db`, `-wal`, `-shm`, `PRAGMA journal_mode = WAL`, or `PRAGMA user_version`)
//! when opening existing databases read-only or when database files do not exist.

use crate::fulltext_cache::{FulltextCache, LIBRARY_DB_NAME, LIBRARY_DIR_NAME};
use crate::lessons_db::{LessonsDb, LESSONS_DB_NAME};
use crate::library_db::LibraryDb;
use crate::{Error, Ledger, Result};
use rusqlite::{config::DbConfig, params, Connection, OpenFlags};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::Duration;

fn sidecar_path(db_path: &Path, suffix: &str) -> PathBuf {
    let mut s = db_path.as_os_str().to_os_string();
    s.push(suffix);
    PathBuf::from(s)
}

fn sqlite_ro_immutable_uri(db_path: &Path) -> Result<String> {
    let abs = std::path::absolute(db_path)?;
    let raw = abs.to_string_lossy();
    let unc_rest = raw.strip_prefix(r"\\?\UNC\");
    let stripped = unc_rest.or_else(|| raw.strip_prefix(r"\\?\")).unwrap_or(&raw);
    let mut norm = stripped.replace('\\', "/");
    if unc_rest.is_some() {
        norm = format!("//{norm}");
    }
    let prefix = if norm.starts_with("//") {
        "file:"
    } else if norm.starts_with('/') {
        "file://"
    } else {
        "file:///"
    };
    let mut enc = String::with_capacity(norm.len());
    for b in norm.bytes() {
        if matches!(b, b'?' | b'#' | b'%' | b' ' | b'&' | b'=') || !(0x20..0x7F).contains(&b) {
            let _ = write!(&mut enc, "%{b:02X}");
        } else {
            enc.push(b as char);
        }
    }
    Ok(format!("{prefix}{enc}?mode=ro&immutable=1"))
}

fn is_wal_mode_db(db_path: &Path) -> bool {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(db_path) else {
        return false;
    };
    let mut hdr = [0u8; 20];
    f.read_exact(&mut hdr).is_ok() && hdr[18] == 2 && hdr[19] == 2
}

/// Open an existing SQLite database strictly read-only without creating files,
/// directories, or WAL/SHM sidecar files on clean/checkpointed DBs, while still
/// attaching cleanly to live `-wal` frames when an active writer holds sidecars.
pub(crate) fn open_readonly_sqlite(db_path: &Path) -> Result<Option<Connection>> {
    if !db_path.is_file() {
        return Ok(None);
    }
    let wal_exists = sidecar_path(db_path, "-wal").is_file();
    let shm_exists = sidecar_path(db_path, "-shm").is_file();

    let conn = if is_wal_mode_db(db_path) && !wal_exists && !shm_exists {
        let uri = sqlite_ro_immutable_uri(db_path)?;
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY
            | OpenFlags::SQLITE_OPEN_NO_MUTEX
            | OpenFlags::SQLITE_OPEN_URI;
        Connection::open_with_flags(&uri, flags)?
    } else {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        Connection::open_with_flags(db_path, flags)?
    };

    conn.busy_timeout(Duration::from_secs(10))?;
    let _ = conn.set_db_config(DbConfig::SQLITE_DBCONFIG_DEFENSIVE, true);
    conn.pragma_update(None, "query_only", "ON")?;
    let _ = conn.pragma_update(None, "trusted_schema", "OFF");
    Ok(Some(conn))
}

pub(crate) fn table_exists(conn: &Connection, table: &str) -> Result<bool> {
    let found: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type IN ('table', 'view') AND name = ?1)",
        params![table],
        |r| r.get(0),
    )?;
    Ok(found)
}

pub(crate) fn column_exists(conn: &Connection, table: &str, col: &str) -> Result<bool> {
    let sql = format!("PRAGMA table_info(\"{}\")", table.replace('"', "\"\""));
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
    for name in rows {
        if name? == col {
            return Ok(true);
        }
    }
    Ok(false)
}

impl Ledger {
    /// Open an existing ledger strictly read-only (`Ok(None)` if `dir/ledger.db` is absent).
    ///
    /// Never creates `dir`, `blobs/`, `ledger.db`, or WAL/SHM sidecars; never modifies schema,
    /// `PRAGMA journal_mode`, or `PRAGMA user_version`. Write methods (`append_*`, `put_blob`,
    /// `restore_sessions`) fail closed with [`Error::ReadOnly`].
    pub fn open_readonly(dir: &Path) -> Result<Option<Ledger>> {
        let db_path = dir.join("ledger.db");
        let Some(conn) = open_readonly_sqlite(&db_path)? else {
            return Ok(None);
        };
        let cols = Self::configure_readonly_conn(&conn)?;
        if cols.is_empty() {
            return Err(Error::Tamper("ledger database has no `event` table".into()));
        }
        let legacy_unchained =
            !cols.iter().any(|c| c == "prev_hash") || !cols.iter().any(|c| c == "event_hash");
        Ok(Some(Ledger {
            conn,
            blob_dir: dir.join("blobs"),
            legacy_unchained,
            read_only: true,
        }))
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only
    }

    pub(crate) fn ensure_writable(&self, op: &str) -> Result<()> {
        if self.read_only {
            return Err(Error::ReadOnly(format!(
                "read-only ledger handle cannot {op}"
            )));
        }
        Ok(())
    }

    fn configure_readonly_conn(conn: &Connection) -> Result<Vec<String>> {
        let mut stmt = conn.prepare("PRAGMA table_info(event)")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(1))?;
        Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
    }
}

impl LessonsDb {
    /// Open `<data_dir>/library/lessons.db` strictly read-only (`Ok(None)` if missing).
    pub fn open_readonly(data_dir: &Path) -> Result<Option<Self>> {
        let db_path = data_dir.join(LIBRARY_DIR_NAME).join(LESSONS_DB_NAME);
        Self::open_readonly_at(&db_path)
    }

    /// Open `db_path` strictly read-only without creating files/dirs or running migrations.
    pub fn open_readonly_at(db_path: &Path) -> Result<Option<Self>> {
        let Some(conn) = open_readonly_sqlite(db_path)? else {
            return Ok(None);
        };
        let _ = conn.pragma_update(None, "foreign_keys", "ON");
        Ok(Some(Self::from_parts(conn, db_path.to_path_buf(), true)))
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only_flag()
    }
}

impl LibraryDb {
    /// Open `<data_dir>/library/library.db` strictly read-only (`Ok(None)` if missing).
    pub fn open_readonly(data_dir: &Path) -> Result<Option<Self>> {
        let library_dir = data_dir.join(LIBRARY_DIR_NAME);
        let db_path = library_dir.join(LIBRARY_DB_NAME);
        let Some(conn) = open_readonly_sqlite(&db_path)? else {
            return Ok(None);
        };
        let _ = conn.pragma_update(None, "foreign_keys", "ON");
        Ok(Some(Self::from_parts(
            conn,
            data_dir.to_path_buf(),
            library_dir,
            true,
        )))
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only_flag()
    }
}

impl FulltextCache {
    /// Open `<data_dir>/library/library.db` strictly read-only (`Ok(None)` if missing).
    pub fn open_readonly(data_dir: &Path) -> Result<Option<Self>> {
        let library_dir = data_dir.join(LIBRARY_DIR_NAME);
        let db_path = library_dir.join(LIBRARY_DB_NAME);
        let Some(conn) = open_readonly_sqlite(&db_path)? else {
            return Ok(None);
        };
        Ok(Some(Self::from_parts(
            conn,
            data_dir.join("blobs"),
            library_dir.join("blobs"),
            true,
        )))
    }

    pub fn is_read_only(&self) -> bool {
        self.read_only_flag()
    }
}
