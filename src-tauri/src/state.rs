//! What the running app holds on to: its paths, profile, open database and
//! log writer.

use std::ffi::OsStr;
use std::sync::{Mutex, MutexGuard, PoisonError};

use sermocino_core::logging::LogGuard;
use sermocino_core::paths::{AppPaths, Profile};
use sermocino_core::store::Store;

/// Environment variable that picks the profile: `test` means [`Profile::Test`].
pub const PROFILE_ENV: &str = "SERMOCINO_PROFILE";

pub struct AppState {
    pub paths: AppPaths,
    pub profile: Profile,
    /// `None` when the database could not be opened.
    pub store: Mutex<Option<Store>>,
    /// Why the database could not be opened, in plain language.
    pub open_error: Mutex<Option<String>>,
}

/// Keeps the background log writer alive until the app exits.
pub struct LogGuardSlot(pub Mutex<Option<LogGuard>>);

/// `test` (any case) means the test profile; anything else, or nothing, the real one.
pub fn profile_from(value: Option<&OsStr>) -> Profile {
    match value {
        Some(v) if v.eq_ignore_ascii_case("test") => Profile::Test,
        _ => Profile::Real,
    }
}

pub fn profile_name(profile: Profile) -> &'static str {
    match profile {
        Profile::Real => "real",
        Profile::Test => "test",
    }
}

/// Locks `mutex`, carrying on after a panic elsewhere: the values guarded here
/// (an optional store or message) are never left half-updated.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_test_selects_the_test_profile() {
        assert_eq!(profile_from(Some(OsStr::new("test"))), Profile::Test);
        assert_eq!(profile_from(Some(OsStr::new("TEST"))), Profile::Test);
        assert_eq!(profile_from(Some(OsStr::new("real"))), Profile::Real);
        assert_eq!(profile_from(Some(OsStr::new("testing"))), Profile::Real);
        assert_eq!(profile_from(Some(OsStr::new(""))), Profile::Real);
        assert_eq!(profile_from(None), Profile::Real);
    }
}
