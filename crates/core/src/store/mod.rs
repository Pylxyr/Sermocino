//! The SQLite database: opening, creating and migrating it, and setting aside
//! one that won't open.

mod migrate;
mod recovery;

pub use recovery::{StrandedFile, and_list, set_aside};

use std::io;
use std::path::Path;

use rusqlite::Connection;
use serde::Serialize;
use thiserror::Error;

/// The schema version Sermocino writes.
pub const SCHEMA_VERSION: i32 = 1;

#[derive(Debug, Error)]
pub enum StoreError {
    #[error("database error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("file error: {0}")]
    Io(#[from] io::Error),
    #[error(
        "this database was made by a different version of Sermocino (schema {found}), so it can't be opened"
    )]
    WrongVersion { found: i32 },
    /// Setting a database aside failed part-way, and some files that had
    /// already moved couldn't be moved back.
    #[error(
        "{cause}, and {} couldn't be moved back",
        and_list(.stranded.iter().map(|f| f.now.display()))
    )]
    NotPutBack {
        #[source]
        cause: io::Error,
        stranded: Vec<StrandedFile>,
    },
}

/// Counts shown on the status window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DbStats {
    pub viewers: u64,
    pub total_points: i64,
    pub timers: u64,
    pub schema_version: i32,
}

/// The open Sermocino database. Owns its one connection.
pub struct Store {
    conn: Connection,
}

impl Store {
    /// Opens `path`, creating the file if it is missing, and migrates it to
    /// [`SCHEMA_VERSION`]. A database this build can't migrate is refused
    /// before anything is written to it.
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        let mut conn = Connection::open(path)?;
        conn.pragma_update(None, "foreign_keys", true)?;
        migrate::to_current(&mut conn)?;
        // After the migration, because switching to WAL writes to the file.
        set_journal_mode(&conn, "wal")?;
        Ok(Self { conn })
    }

    pub fn stats(&self) -> Result<DbStats, StoreError> {
        let (viewers, total_points) = self.conn.query_one(
            "SELECT COUNT(*), COALESCE(SUM(points), 0) FROM viewer_stats",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let timers = self
            .conn
            .query_one("SELECT COUNT(*) FROM timers", [], |r| r.get(0))?;
        Ok(DbStats {
            viewers,
            total_points,
            timers,
            schema_version: self.schema_version()?,
        })
    }

    pub fn schema_version(&self) -> Result<i32, StoreError> {
        Ok(user_version(&self.conn)?)
    }

    /// The user tables, sorted by name. SQLite's own `sqlite_*` tables are left out.
    pub fn table_names(&self) -> Result<Vec<String>, StoreError> {
        let mut stmt = self.conn.prepare(
            "SELECT name FROM sqlite_schema
             WHERE type = 'table' AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
             ORDER BY name",
        )?;
        let names = stmt
            .query_map([], |r| r.get(0))?
            .collect::<Result<Vec<String>, _>>()?;
        Ok(names)
    }
}

fn user_version(conn: &Connection) -> rusqlite::Result<i32> {
    conn.pragma_query_value(None, "user_version", |r| r.get(0))
}

/// Sets the journal mode and checks SQLite really switched to it.
fn set_journal_mode(conn: &Connection, mode: &str) -> Result<(), StoreError> {
    let actual: String = conn.pragma_update_and_check(None, "journal_mode", mode, |r| r.get(0))?;
    if actual.eq_ignore_ascii_case(mode) {
        Ok(())
    } else {
        Err(StoreError::Io(io::Error::other(format!(
            "SQLite kept journal mode {actual} instead of {mode}"
        ))))
    }
}
