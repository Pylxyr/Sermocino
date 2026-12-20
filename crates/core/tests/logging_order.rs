use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use sermocino_core::logging::{LogGuard, LoggingError, init_logging};
use tempfile::TempDir;

// The global subscriber can be installed once per process, and this file's
// tests share a process. Both start from the same first call, made once on a
// logs folder that is two levels deep and doesn't exist yet.
struct FirstInit {
    _root: TempDir,
    logs: PathBuf,
    result: Result<LogGuard, LoggingError>,
}

static FIRST: LazyLock<FirstInit> = LazyLock::new(|| {
    let root = tempfile::tempdir().unwrap();
    let logs = root.path().join("outer").join("logs");
    assert!(!logs.exists());
    let result = init_logging(&logs);
    FirstInit {
        _root: root,
        logs,
        result,
    }
});

#[test]
fn init_creates_a_missing_logs_dir() {
    assert!(
        FIRST.result.is_ok(),
        "first init: {:?}",
        FIRST.result.as_ref().err()
    );
    assert!(Path::new(&FIRST.logs).is_dir());
}

#[test]
fn a_second_init_creates_no_files() {
    assert!(FIRST.result.is_ok());
    let root = tempfile::tempdir().unwrap();
    let other = root.path().join("never-created");

    assert!(matches!(
        init_logging(&other),
        Err(LoggingError::AlreadyInitialised)
    ));
    assert!(!other.exists(), "the second init must not touch the disk");
}
