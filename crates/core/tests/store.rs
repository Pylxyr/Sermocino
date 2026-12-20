use std::fs;

use rusqlite::Connection;
use sermocino_core::store::{DbStats, SCHEMA_VERSION, Store, StoreError};

/// Every table a new Sermocino database has, sorted by name.
const TABLES: [&str; 6] = [
    "command_usage",
    "filter_lists",
    "meta",
    "settings",
    "timers",
    "viewer_stats",
];

fn new_db_path(tmp: &tempfile::TempDir) -> std::path::PathBuf {
    tmp.path().join("José Ñ data").join("sermocino.db")
}

#[test]
fn open_creates_the_file() {
    let tmp = tempfile::tempdir().unwrap();
    let path = new_db_path(&tmp);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    assert!(!path.exists());

    drop(Store::open(&path).unwrap());

    assert!(path.is_file());
}

#[test]
fn new_db_is_version_1() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("new.db")).unwrap();

    assert_eq!(SCHEMA_VERSION, 1);
    assert_eq!(store.schema_version().unwrap(), 1);
    assert_eq!(
        store.stats().unwrap(),
        DbStats {
            viewers: 0,
            total_points: 0,
            timers: 0,
            schema_version: 1
        }
    );
}

#[test]
fn new_db_has_exactly_the_sermocino_tables() {
    let tmp = tempfile::tempdir().unwrap();
    let store = Store::open(&tmp.path().join("new.db")).unwrap();

    assert_eq!(store.table_names().unwrap(), TABLES);
}

#[test]
fn new_db_names_its_app() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("new.db");
    drop(Store::open(&path).unwrap());

    let app: String = Connection::open(&path)
        .unwrap()
        .query_one("SELECT value FROM meta WHERE key = 'app'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(app, "sermocino");
}

#[test]
fn reopening_changes_nothing() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("new.db");
    drop(Store::open(&path).unwrap());
    Connection::open(&path)
        .unwrap()
        .execute(
            "INSERT INTO viewer_stats (user_id, display_name, points, updated_at)
             VALUES ('1', 'Alice', 10, 1700000000.0)",
            [],
        )
        .unwrap();

    let store = Store::open(&path).unwrap();

    assert_eq!(store.schema_version().unwrap(), 1);
    assert_eq!(store.table_names().unwrap(), TABLES);
    let stats = store.stats().unwrap();
    assert_eq!((stats.viewers, stats.total_points), (1, 10));
}

#[test]
fn open_uses_wal_mode() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("new.db");
    drop(Store::open(&path).unwrap());

    // WAL mode is stored in the file, so a plain connection still sees it.
    let mode: String = Connection::open(&path)
        .unwrap()
        .pragma_query_value(None, "journal_mode", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "wal");
}

#[test]
fn unknown_version_is_refused_and_left_unchanged() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("new.db");
    drop(Store::open(&path).unwrap());
    // Closed with journal mode DELETE, so the file alone is the whole
    // database and its bytes can be compared.
    let conn = Connection::open(&path).unwrap();
    conn.pragma_update(None, "user_version", 7).unwrap();
    let mode: String = conn
        .pragma_update_and_check(None, "journal_mode", "DELETE", |r| r.get(0))
        .unwrap();
    assert_eq!(mode, "delete");
    conn.close().unwrap();
    let before = fs::read(&path).unwrap();

    let result = Store::open(&path);

    assert!(
        matches!(result, Err(StoreError::WrongVersion { found: 7 })),
        "{:?}",
        result.err()
    );
    // Lower case with no full stop, like every core error: the window makes
    // it a sentence.
    assert_eq!(
        result.err().unwrap().to_string(),
        "this database was made by a different version of Sermocino (schema 7), so it can't be opened"
    );
    assert!(fs::read(&path).unwrap() == before, "the database changed");
    let version: i32 = Connection::open(&path)
        .unwrap()
        .pragma_query_value(None, "user_version", |r| r.get(0))
        .unwrap();
    assert_eq!(version, 7);
}
