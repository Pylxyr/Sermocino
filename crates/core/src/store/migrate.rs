//! Schema versions, tracked in `PRAGMA user_version`.
//!
//! - 0: a new, empty file. Gets `schema.sql`.
//! - 1: Sermocino's schema.
//!
//! Each step runs in one transaction, so a failed step changes nothing.

use rusqlite::Connection;

use super::{SCHEMA_VERSION, StoreError, user_version};

const SCHEMA: &str = include_str!("schema.sql");

/// Brings `conn` up to [`SCHEMA_VERSION`], or fails with `WrongVersion` for a
/// version this build cannot migrate from.
pub(super) fn to_current(conn: &mut Connection) -> Result<(), StoreError> {
    loop {
        match user_version(conn)? {
            0 => step(conn, SCHEMA, 1)?,
            SCHEMA_VERSION => return Ok(()),
            found => return Err(StoreError::WrongVersion { found }),
        }
        tracing::info!(version = user_version(conn)?, "database migrated");
    }
}

fn step(conn: &mut Connection, sql: &str, version: i32) -> Result<(), StoreError> {
    let tx = conn.transaction()?;
    tx.execute_batch(sql)?;
    tx.pragma_update(None, "user_version", version)?;
    tx.commit()?;
    Ok(())
}
