//! `SQLite` WAL connection management, PRAGMA configuration, and concurrent reader handles.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use rusqlite::{Connection, OpenFlags};

use crate::error::StorageError;
use crate::migrations;

/// Primary read/write handle for the local `meta.sqlite` database.
#[derive(Debug)]
pub struct MetaDatabase {
    conn: Connection,
    path: Option<PathBuf>,
}

impl MetaDatabase {
    /// Opens (or creates) a file-backed `meta.sqlite` database in `WAL` mode and runs migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, StorageError> {
        let path_ref = path.as_ref();
        if let Some(parent) = path_ref.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }

        let mut conn = Connection::open(path_ref)?;
        Self::configure_connection(&conn, true)?;
        migrations::run_migrations(&mut conn)?;

        Ok(Self {
            conn,
            path: Some(path_ref.to_path_buf()),
        })
    }

    /// Opens an ephemeral in-memory `meta.sqlite` database with full v1 schema applied.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        let mut conn = Connection::open_in_memory()?;
        Self::configure_connection(&conn, false)?;
        migrations::run_migrations(&mut conn)?;

        Ok(Self { conn, path: None })
    }

    /// Opens an independent read-only `SQLite` connection for concurrent `WAL` reader threads.
    pub fn open_reader_for_path(path: impl AsRef<Path>) -> Result<Connection, StorageError> {
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        let conn = Connection::open_with_flags(path.as_ref(), flags)?;
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;",
        )?;
        Ok(conn)
    }

    /// Returns a shared reference to the underlying `rusqlite::Connection`.
    #[must_use]
    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// Returns a mutable reference to the underlying `rusqlite::Connection`.
    pub fn conn_mut(&mut self) -> &mut Connection {
        &mut self.conn
    }

    /// Returns the filesystem path for file-backed databases, or `None` for `:memory:`.
    #[must_use]
    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    /// Reads the current `PRAGMA user_version` from the database header.
    pub fn schema_version(&self) -> Result<i64, StorageError> {
        let version: i64 = self
            .conn
            .query_row("PRAGMA user_version;", [], |row| row.get(0))?;
        Ok(version)
    }

    /// Configures mandatory `SQLite` pragmas (`foreign_keys`, `busy_timeout`, `temp_store`, and
    /// optionally `WAL` + `synchronous = NORMAL` + `mmap_size = 64 MiB`).
    pub fn configure_connection(conn: &Connection, enable_wal: bool) -> Result<(), StorageError> {
        conn.execute_batch(
            "PRAGMA busy_timeout = 5000;
             PRAGMA foreign_keys = ON;
             PRAGMA temp_store = MEMORY;",
        )?;
        if enable_wal {
            conn.execute_batch(
                "PRAGMA journal_mode = WAL;
                 PRAGMA synchronous = NORMAL;
                 PRAGMA mmap_size = 67108864;",
            )?;
        }
        Ok(())
    }

    /// Returns the current wall-clock time as Unix epoch milliseconds.
    #[must_use]
    pub fn now_unix_ms() -> i64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()
            .and_then(|dur| i64::try_from(dur.as_millis()).ok())
            .unwrap_or(0)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use rusqlite::params;

    use super::*;

    struct TempDirGuard(PathBuf);

    impl TempDirGuard {
        fn new(label: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let seq = COUNTER.fetch_add(1, Ordering::Relaxed);
            let pid = std::process::id();
            let dir = std::env::temp_dir().join(format!("ink_storage_db_{label}_{pid}_{seq}"));
            std::fs::create_dir_all(&dir).expect("temp test dir should be created");
            Self(dir)
        }

        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn open_in_memory_configures_pragmas_and_migrations() {
        let db = MetaDatabase::open_in_memory().expect("in-memory MetaDatabase should open");
        assert!(db.path().is_none());
        assert_eq!(
            db.schema_version().expect("schema_version should query"),
            migrations::CURRENT_SCHEMA_VERSION
        );

        let foreign_keys: i64 = db
            .conn()
            .query_row("PRAGMA foreign_keys;", [], |row| row.get(0))
            .expect("foreign_keys pragma should query");
        assert_eq!(foreign_keys, 1);

        let busy_timeout: i64 = db
            .conn()
            .query_row("PRAGMA busy_timeout;", [], |row| row.get(0))
            .expect("busy_timeout pragma should query");
        assert_eq!(busy_timeout, 5000);
    }

    #[test]
    fn open_file_backed_enables_wal_and_concurrent_reader() {
        let temp = TempDirGuard::new("wal_reader");
        let db_path = temp.path().join("nested").join("meta.sqlite");

        let db = MetaDatabase::open(&db_path).expect("file-backed MetaDatabase should open");
        assert_eq!(db.path(), Some(db_path.as_path()));
        assert_eq!(
            db.schema_version().expect("schema_version should query"),
            migrations::CURRENT_SCHEMA_VERSION
        );

        let journal_mode: String = db
            .conn()
            .query_row("PRAGMA journal_mode;", [], |row| row.get(0))
            .expect("journal_mode should query");
        assert_eq!(journal_mode.to_ascii_lowercase(), "wal");

        let synchronous: i64 = db
            .conn()
            .query_row("PRAGMA synchronous;", [], |row| row.get(0))
            .expect("synchronous pragma should query");
        assert_eq!(synchronous, 1); // NORMAL

        let now = MetaDatabase::now_unix_ms();
        db.conn()
            .execute(
                "INSERT INTO folders (id, parent_id, name, order_key, created_at_ms, updated_at_ms) \
                 VALUES (?1, NULL, ?2, ?3, ?4, ?4)",
                params!["fld_wal", "Calculus", "0|hzzzzz:", now],
            )
            .expect("folder insert should succeed");

        let reader = MetaDatabase::open_reader_for_path(&db_path).expect("WAL reader should open");
        let name: String = reader
            .query_row(
                "SELECT name FROM folders WHERE id = ?1",
                params!["fld_wal"],
                |row| row.get(0),
            )
            .expect("reader should see committed row");
        assert_eq!(name, "Calculus");

        let write_attempt = reader.execute(
            "INSERT INTO folders (id, parent_id, name, order_key, created_at_ms, updated_at_ms) \
             VALUES ('fld_ro', NULL, 'Blocked', '0|hzzzzr:', 1, 1)",
            [],
        );
        assert!(
            write_attempt.is_err(),
            "read-only WAL reader connection must reject writes"
        );
        drop(reader);
        drop(db);
    }

    #[test]
    fn now_unix_ms_is_plausible_epoch() {
        let now = MetaDatabase::now_unix_ms();
        assert!(now > 1_700_000_000_000, "unexpected epoch ms: {now}");
    }
}
