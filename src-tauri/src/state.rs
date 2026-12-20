//! What the running app holds on to: its paths, profile, open database, the
//! bot and the log writer.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use sermocino_core::logging::LogGuard;
use sermocino_core::paths::{AppPaths, Profile};
use sermocino_core::secrets::SecretStore;
use sermocino_core::store::Store;
use tokio_util::sync::CancellationToken;

use crate::bot::BotSlot;

/// Lock order: `bot`, then `profile`, then `store`, then `open_error`. `bot`
/// is held while the bot starts or stops, across awaits, so it comes first
/// and the others are never held across an await. A command that reads the
/// profile holds it for as long as it uses the store, so a switch can't
/// change one without the other. `sign_in` is never held with another lock,
/// and `sign_in_running` is held for a whole sign-in, outside them all.
pub struct AppState {
    pub paths: AppPaths,
    /// The profile in use; changed by `switch_profile`.
    pub profile: Mutex<Profile>,
    /// `None` when the database could not be opened.
    pub store: Mutex<Option<Store>>,
    /// Why the database could not be opened, in plain language.
    pub open_error: Mutex<Option<String>>,
    /// Where the Twitch app credentials and sign-ins are kept.
    pub secrets: Arc<dyn SecretStore>,
    /// Talks to Twitch.
    pub http: reqwest::Client,
    /// Ends the sign-in in progress, if any.
    pub sign_in: Mutex<Option<CancellationToken>>,
    /// Held while a sign-in runs, so the next one waits until the callback
    /// port is free again.
    pub sign_in_running: tauri::async_runtime::Mutex<()>,
    /// The bot, while there is one.
    pub bot: BotSlot,
}

/// Keeps the background log writer alive until the app exits.
pub struct LogGuardSlot(pub Mutex<Option<LogGuard>>);

/// Locks `mutex`, carrying on after a panic elsewhere: the values guarded here
/// (the profile, an optional store or message) are never left half-updated.
pub fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
