//! Where Sermocino keeps its files on Windows.
//!
//! Data (database, sounds, backups) lives under `%APPDATA%\Sermocino`; logs
//! live under `%LOCALAPPDATA%\Sermocino\logs`.

use std::env;
use std::io;
use std::path::{Path, PathBuf};

use thiserror::Error;

pub use crate::profile::Profile;

const APP_DIR: &str = "Sermocino";

#[derive(Debug, Error)]
pub enum PathsError {
    #[error("environment variable {0} is not set")]
    MissingEnv(&'static str),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppPaths {
    pub data_dir: PathBuf,
    pub logs_dir: PathBuf,
}

impl AppPaths {
    /// Resolves the real Windows locations from `APPDATA` and `LOCALAPPDATA`.
    pub fn from_env() -> Result<Self, PathsError> {
        // `var_os` keeps non-ASCII user names intact; `var` would reject them.
        let appdata = env::var_os("APPDATA").ok_or(PathsError::MissingEnv("APPDATA"))?;
        let local_appdata =
            env::var_os("LOCALAPPDATA").ok_or(PathsError::MissingEnv("LOCALAPPDATA"))?;

        Ok(Self {
            data_dir: PathBuf::from(appdata).join(APP_DIR),
            logs_dir: PathBuf::from(local_appdata).join(APP_DIR).join("logs"),
        })
    }

    /// Lays out every path below `root` (`root/data`, `root/logs`). For tests.
    pub fn under(root: &Path) -> Self {
        Self {
            data_dir: root.join("data"),
            logs_dir: root.join("logs"),
        }
    }

    pub fn db_path(&self, profile: Profile) -> PathBuf {
        let file = match profile {
            Profile::Real => "sermocino.db",
            Profile::Test => "sermocino-test.db",
        };
        self.data_dir.join(file)
    }

    /// Remembers which profile was chosen last (`active-profile`).
    pub fn profile_file(&self) -> PathBuf {
        self.data_dir.join("active-profile")
    }

    pub fn sounds_dir(&self) -> PathBuf {
        self.data_dir.join("sounds")
    }

    pub fn backups_dir(&self) -> PathBuf {
        self.data_dir.join("backups")
    }

    /// Creates every directory the app writes to. Does not create any database file.
    pub fn ensure_dirs(&self) -> io::Result<()> {
        for dir in [
            &self.data_dir,
            &self.sounds_dir(),
            &self.backups_dir(),
            &self.logs_dir,
        ] {
            std::fs::create_dir_all(dir)?;
        }
        Ok(())
    }
}
