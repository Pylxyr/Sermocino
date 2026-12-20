//! Moving a database that won't open out of the way, so a fresh one can be
//! created in its place. Nothing is deleted.

use std::ffi::{OsStr, OsString};
use std::fmt::Display;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::StoreError;

/// SQLite's files beside the main one, in the order they are moved.
const SIDECARS: [&str; 2] = ["-wal", "-shm"];

/// Moves `db_path` and its `-wal` and `-shm` files into `backups_dir` as
/// `<stem>-set-aside-<stamp>.db` (then `-2`, `-3`… if that name or one of its
/// sidecar names is taken), and returns the main file's new path. Nothing in
/// `backups_dir` is ever overwritten.
///
/// The main file moves first; if it can't, nothing moves. If a sidecar can't
/// move, everything already moved is put back and the sidecar's error is
/// returned: a stale WAL left beside a new database could be replayed into it.
/// If putting back fails too, the error is [`StoreError::NotPutBack`], naming
/// the files left in `backups_dir` and where each belongs.
pub fn set_aside(db_path: &Path, backups_dir: &Path, stamp: &str) -> Result<PathBuf, StoreError> {
    set_aside_with(db_path, backups_dir, stamp, |from, to| fs::rename(from, to))
}

/// [`set_aside`] with the move itself passed in, so tests can make it fail.
fn set_aside_with(
    db_path: &Path,
    backups_dir: &Path,
    stamp: &str,
    mut rename: impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Result<PathBuf, StoreError> {
    let stem = db_path
        .file_stem()
        .ok_or_else(|| io::Error::other(format!("{} has no file name", db_path.display())))?;
    fs::create_dir_all(backups_dir)?;
    let target = free_name(backups_dir, stem, stamp)?;

    rename(db_path, &target)?;
    let mut moved = vec![(db_path.to_owned(), target.clone())];
    for suffix in SIDECARS {
        let from = with_suffix(db_path, suffix);
        let to = with_suffix(&target, suffix);
        match rename(&from, &to) {
            Ok(()) => moved.push((from, to)),
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(cause) => {
                let stranded = put_back(&moved, &mut rename);
                return Err(if stranded.is_empty() {
                    cause.into()
                } else {
                    StoreError::NotPutBack { cause, stranded }
                });
            }
        }
    }
    tracing::info!(from = %db_path.display(), to = %target.display(), "database set aside");
    Ok(target)
}

/// The first `<stem>-set-aside-<stamp>[-n].db` in `dir` for which neither it
/// nor its `-wal` or `-shm` name exists yet.
fn free_name(dir: &Path, stem: &OsStr, stamp: &str) -> io::Result<PathBuf> {
    let mut n = 1u32;
    loop {
        let mut name = OsString::from(stem);
        name.push(format!("-set-aside-{stamp}"));
        if n > 1 {
            name.push(format!("-{n}"));
        }
        name.push(".db");
        let candidate = dir.join(name);
        if !taken(&candidate)? {
            return Ok(candidate);
        }
        n += 1;
    }
}

/// Whether `main` or one of its sidecar names already exists.
fn taken(main: &Path) -> io::Result<bool> {
    for suffix in std::iter::once("").chain(SIDECARS) {
        if with_suffix(main, suffix).try_exists()? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A file that was set aside and couldn't be moved back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StrandedFile {
    /// Where it is now, in the backups folder.
    pub now: PathBuf,
    /// Where it belongs, under its original name.
    pub home: PathBuf,
}

/// Moves each `(home, now)` back, main file first, and returns the files that
/// are still away. If the main file can't go back, its sidecars stay beside it
/// rather than go home alone: a WAL with no database beside it would be
/// replayed into the next database created there.
fn put_back(
    moved: &[(PathBuf, PathBuf)],
    rename: &mut impl FnMut(&Path, &Path) -> io::Result<()>,
) -> Vec<StrandedFile> {
    let stranded = |(home, now): &(PathBuf, PathBuf)| StrandedFile {
        now: now.clone(),
        home: home.clone(),
    };
    let Some((main, sidecars)) = moved.split_first() else {
        return Vec::new();
    };
    if let Err(err) = rename(&main.1, &main.0) {
        log_not_put_back(main, &err);
        return moved.iter().map(stranded).collect();
    }
    sidecars
        .iter()
        .filter(|file| match rename(&file.1, &file.0) {
            Ok(()) => false,
            Err(err) => {
                log_not_put_back(file, &err);
                true
            }
        })
        .map(stranded)
        .collect()
}

fn log_not_put_back((home, now): &(PathBuf, PathBuf), err: &io::Error) {
    tracing::error!(
        from = %now.display(),
        to = %home.display(),
        %err,
        "could not put a database file back"
    );
}

/// `a`, `a and b`, `a, b and c`: items joined for a sentence.
pub fn and_list(items: impl IntoIterator<Item = impl Display>) -> String {
    let shown: Vec<String> = items.into_iter().map(|i| i.to_string()).collect();
    match shown.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// `path` with `suffix` added to its file name (`a.db` → `a.db-wal`).
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(suffix);
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    const STAMP: &str = "20261220-101500";

    /// A data folder with `sermocino.db` and the given sidecars, and where the
    /// backups go.
    fn layout(sidecars: &[&str]) -> (tempfile::TempDir, PathBuf, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("data");
        fs::create_dir_all(&data).unwrap();
        let db = data.join("sermocino.db");
        fs::write(&db, b"db").unwrap();
        for suffix in sidecars {
            fs::write(with_suffix(&db, suffix), suffix.as_bytes()).unwrap();
        }
        let backups = data.join("backups");
        (tmp, db, backups)
    }

    /// Sets `db` aside with every move numbered from 1; the moves listed in
    /// `failing` fail, the others really happen.
    fn set_aside_failing(db: &Path, backups: &Path, failing: &[u32]) -> StoreError {
        let mut calls = 0;
        set_aside_with(db, backups, STAMP, |from, to| {
            calls += 1;
            if failing.contains(&calls) {
                Err(io::Error::from(io::ErrorKind::PermissionDenied))
            } else {
                fs::rename(from, to)
            }
        })
        .unwrap_err()
    }

    fn stranded_of(err: &StoreError) -> &[StrandedFile] {
        let StoreError::NotPutBack { cause, stranded } = err else {
            panic!("expected NotPutBack, got {err:?}");
        };
        assert_eq!(cause.kind(), io::ErrorKind::PermissionDenied);
        stranded
    }

    /// Moves: 1 main, 2 `-wal` (fails), 3 main back (fails).
    #[test]
    fn a_failed_put_back_names_the_stranded_files() {
        let (_tmp, db, backups) = layout(&["-wal"]);

        let err = set_aside_failing(&db, &backups, &[2, 3]);

        let now = backups.join("sermocino-set-aside-20261220-101500.db");
        assert_eq!(
            stranded_of(&err),
            [StrandedFile {
                now: now.clone(),
                home: db.clone()
            }]
        );
        assert_eq!(fs::read(&now).unwrap(), b"db");
        assert!(err.to_string().contains(&now.display().to_string()));
    }

    /// Moves: 1 main, 2 `-wal`, 3 `-shm` (fails), 4 main back (fails). The
    /// `-wal` must stay beside the main file, never alone in the data folder.
    #[test]
    fn a_main_file_that_cant_go_back_keeps_its_sidecars() {
        let (_tmp, db, backups) = layout(&["-wal", "-shm"]);

        let err = set_aside_failing(&db, &backups, &[3, 4]);

        let now = backups.join("sermocino-set-aside-20261220-101500.db");
        let now_wal = with_suffix(&now, "-wal");
        assert_eq!(
            stranded_of(&err),
            [
                StrandedFile {
                    now: now.clone(),
                    home: db.clone()
                },
                StrandedFile {
                    now: now_wal.clone(),
                    home: with_suffix(&db, "-wal")
                },
            ]
        );
        assert!(!db.exists());
        assert!(!with_suffix(&db, "-wal").exists());
        assert_eq!(fs::read(&now_wal).unwrap(), b"-wal");
        assert_eq!(fs::read(with_suffix(&db, "-shm")).unwrap(), b"-shm");
        let message = err.to_string();
        assert!(message.contains(&now.display().to_string()), "{message}");
        assert!(
            message.contains(&now_wal.display().to_string()),
            "{message}"
        );
    }

    /// Moves: 1 main, 2 `-wal`, 3 `-shm` (fails), 4 main back, 5 `-wal` back
    /// (fails). The main file is home; only the `-wal` is stranded.
    #[test]
    fn a_sidecar_that_cant_go_back_is_named_alone() {
        let (_tmp, db, backups) = layout(&["-wal", "-shm"]);

        let err = set_aside_failing(&db, &backups, &[3, 5]);

        let now_wal = backups.join("sermocino-set-aside-20261220-101500.db-wal");
        assert_eq!(
            stranded_of(&err),
            [StrandedFile {
                now: now_wal.clone(),
                home: with_suffix(&db, "-wal")
            }]
        );
        assert_eq!(fs::read(&db).unwrap(), b"db");
        assert_eq!(fs::read(&now_wal).unwrap(), b"-wal");
    }

    #[test]
    fn lists_read_as_a_sentence() {
        assert_eq!(and_list(["a"]), "a");
        assert_eq!(and_list(["a", "b"]), "a and b");
        assert_eq!(and_list(["a", "b", "c"]), "a, b and c");
    }
}
