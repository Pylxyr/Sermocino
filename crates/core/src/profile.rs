//! Which profile Sermocino runs, and the file that remembers it.
//!
//! The real profile is the owner's own channel; the test profile uses a
//! separate test channel and its own database. The choice is kept in
//! `active-profile` in the data folder, so it survives a restart.

use std::fs;
use std::io;

use serde::{Deserialize, Serialize};

use crate::paths::AppPaths;

/// Which database (and, later, which Twitch accounts) a run uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Profile {
    Real,
    Test,
}

impl Profile {
    /// The name in the profile file, the log and the UI: `real` or `test`.
    pub fn name(self) -> &'static str {
        match self {
            Profile::Real => "real",
            Profile::Test => "test",
        }
    }

    /// The profile with exactly this name; `None` for anything else.
    pub fn from_name(name: &str) -> Option<Profile> {
        match name {
            "real" => Some(Profile::Real),
            "test" => Some(Profile::Test),
            _ => None,
        }
    }
}

/// The profile chosen last time. A missing file means the real profile, and
/// so does one that can't be read or holds anything else (with a warning).
pub fn read_active(paths: &AppPaths) -> Profile {
    let file = paths.profile_file();
    let content = match fs::read_to_string(&file) {
        Ok(content) => content,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Profile::Real,
        Err(err) => {
            tracing::warn!(file = %file.display(), %err, "could not read the profile file; using the real profile");
            return Profile::Real;
        }
    };
    let name = content.trim();
    Profile::from_name(name).unwrap_or_else(|| {
        tracing::warn!(file = %file.display(), content = name, "unknown profile in the profile file; using the real profile");
        Profile::Real
    })
}

/// Remembers `profile` for the next start. Writes a temporary file and renames
/// it over the old one, so a crash never leaves a half-written file.
pub fn write_active(paths: &AppPaths, profile: Profile) -> io::Result<()> {
    let file = paths.profile_file();
    let tmp = file.with_extension("tmp");
    fs::write(&tmp, format!("{}\n", profile.name()))?;
    fs::rename(&tmp, &file).inspect_err(|_| {
        // Best effort: a leftover temporary file is harmless.
        let _ = fs::remove_file(&tmp);
    })
}
