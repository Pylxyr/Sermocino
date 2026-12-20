use std::fs;
use std::io::ErrorKind;
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

use sermocino_core::paths::{AppPaths, Profile};
use sermocino_core::store::{Store, StoreError, set_aside};

const STAMP: &str = "20261220-101500";
const DB: &[u8] = b"main database bytes";
const WAL: &[u8] = b"write-ahead log bytes";
const SHM: &[u8] = b"shared memory bytes";

/// A data folder holding `sermocino.db` and its `-wal` and `-shm` files, plus
/// an empty backups folder, all below a temporary directory.
struct Layout {
    _tmp: tempfile::TempDir,
    paths: AppPaths,
}

impl Layout {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let paths = AppPaths::under(&tmp.path().join("José Ñ"));
        paths.ensure_dirs().unwrap();
        Self { _tmp: tmp, paths }
    }

    fn with_all_three() -> Self {
        let layout = Self::new();
        fs::write(layout.db(), DB).unwrap();
        fs::write(sidecar(&layout.db(), "-wal"), WAL).unwrap();
        fs::write(sidecar(&layout.db(), "-shm"), SHM).unwrap();
        layout
    }

    fn db(&self) -> PathBuf {
        self.paths.db_path(Profile::Real)
    }

    fn backups(&self) -> PathBuf {
        self.paths.backups_dir()
    }

    fn set_aside(&self) -> Result<PathBuf, StoreError> {
        set_aside(&self.db(), &self.backups(), STAMP)
    }

    /// File names in the backups folder, sorted.
    fn backup_names(&self) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(self.backups())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
}

fn sidecar(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap().to_owned();
    name.push(suffix);
    path.with_file_name(name)
}

#[test]
fn moves_the_database_and_its_sidecars() {
    let layout = Layout::with_all_three();

    let moved = layout.set_aside().unwrap();

    assert_eq!(
        moved,
        layout
            .backups()
            .join("sermocino-set-aside-20261220-101500.db")
    );
    assert_eq!(fs::read(&moved).unwrap(), DB);
    assert_eq!(fs::read(sidecar(&moved, "-wal")).unwrap(), WAL);
    assert_eq!(fs::read(sidecar(&moved, "-shm")).unwrap(), SHM);
    for suffix in ["", "-wal", "-shm"] {
        assert!(
            !sidecar(&layout.db(), suffix).exists(),
            "{suffix} left behind"
        );
    }
}

#[test]
fn picks_a_free_name_when_taken() {
    let layout = Layout::with_all_three();
    let taken = layout
        .backups()
        .join("sermocino-set-aside-20261220-101500.db");
    fs::write(&taken, b"an earlier one").unwrap();

    let moved = layout.set_aside().unwrap();

    assert_eq!(
        moved,
        layout
            .backups()
            .join("sermocino-set-aside-20261220-101500-2.db")
    );
    assert_eq!(fs::read(&taken).unwrap(), b"an earlier one");
    assert_eq!(fs::read(&moved).unwrap(), DB);
    assert_eq!(fs::read(sidecar(&moved, "-wal")).unwrap(), WAL);
}

#[test]
fn missing_sidecars_are_fine() {
    let layout = Layout::new();
    fs::write(layout.db(), DB).unwrap();

    let moved = layout.set_aside().unwrap();

    assert_eq!(fs::read(&moved).unwrap(), DB);
    assert_eq!(
        layout.backup_names(),
        ["sermocino-set-aside-20261220-101500.db"]
    );
    assert!(!layout.db().exists());
}

#[test]
fn missing_database_is_an_error() {
    let layout = Layout::new();

    let err = layout.set_aside().unwrap_err();

    let StoreError::Io(io) = err else {
        panic!("expected a file error, got {err:?}");
    };
    assert_eq!(io.kind(), ErrorKind::NotFound);
    assert!(layout.backup_names().is_empty());
}

#[test]
fn a_leftover_sidecar_makes_the_name_taken() {
    let layout = Layout::with_all_three();
    let leftover = layout
        .backups()
        .join("sermocino-set-aside-20261220-101500.db-wal");
    fs::write(&leftover, b"an earlier wal").unwrap();

    let moved = layout.set_aside().unwrap();

    assert_eq!(
        moved,
        layout
            .backups()
            .join("sermocino-set-aside-20261220-101500-2.db")
    );
    assert_eq!(fs::read(&leftover).unwrap(), b"an earlier wal");
    assert_eq!(fs::read(sidecar(&moved, "-wal")).unwrap(), WAL);
    assert_eq!(fs::read(sidecar(&moved, "-shm")).unwrap(), SHM);
}

#[test]
fn a_stuck_sidecar_puts_everything_back() {
    let layout = Layout::with_all_three();
    // Open with no sharing, as another program holding the file would, so it
    // can't be moved.
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(sidecar(&layout.db(), "-shm"))
        .unwrap();

    let err = layout.set_aside().unwrap_err();
    drop(held);

    assert!(matches!(err, StoreError::Io(_)), "got {err:?}");
    assert_eq!(fs::read(layout.db()).unwrap(), DB);
    assert_eq!(fs::read(sidecar(&layout.db(), "-wal")).unwrap(), WAL);
    assert_eq!(fs::read(sidecar(&layout.db(), "-shm")).unwrap(), SHM);
    assert!(layout.backup_names().is_empty());
}

#[test]
fn a_fresh_database_opens_after_set_aside() {
    let layout = Layout::new();
    fs::write(layout.db(), b"not a database").unwrap();
    assert!(Store::open(&layout.db()).is_err());

    let moved = layout.set_aside().unwrap();
    let store = Store::open(&layout.db()).unwrap();

    assert_eq!(store.schema_version().unwrap(), 1);
    assert_eq!(fs::read(moved).unwrap(), b"not a database");
}
