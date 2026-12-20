mod bot;
mod commands;
mod setup;
mod startup_error;
mod state;
mod tray;

use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use sermocino_core::bot::setup_complete;
use sermocino_core::logging::init_logging;
use sermocino_core::paths::AppPaths;
use sermocino_core::profile::read_active;
use sermocino_core::secrets::CredentialManager;
use sermocino_core::store::Store;
use tauri::{AppHandle, Manager, RunEvent, WindowEvent};

use crate::bot::BotSlot;
use crate::startup_error::{failure_text, show};
use crate::state::{AppState, LogGuardSlot, lock};

const MAIN_WINDOW: &str = "main";

/// Where the logs go, once known, so the startup error can point to them.
static LOGS_DIR: OnceLock<PathBuf> = OnceLock::new();

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let built = tauri::Builder::default()
        // First, so a second launch hands over to this one before anything
        // else starts, and never opens the database.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            tracing::info!("second launch: showing the running window");
            show_main_window(app);
        }))
        .plugin(tauri_plugin_opener::init())
        .setup(|app| start(app.handle()))
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event
                && window.label() == MAIN_WINDOW
            {
                api.prevent_close();
                if let Err(err) = window.hide() {
                    tracing::warn!(%err, "could not hide the window");
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            bot::start_bot,
            bot::stop_bot,
            bot::get_bot_state,
            commands::get_status,
            commands::open_data_folder,
            commands::recover_database,
            commands::switch_profile,
            setup::get_setup,
            setup::save_app_credentials,
            setup::sign_in,
            setup::cancel_sign_in,
            setup::sign_out,
        ])
        .build(tauri::generate_context!());
    match built {
        Ok(app) => app.run(|app, event| {
            if let RunEvent::Exit = event {
                shut_down(app);
            }
        }),
        Err(err) => {
            tracing::error!(%err, "Sermocino could not start");
            show(&failure_text(
                &startup_reason(&err),
                LOGS_DIR.get().map(PathBuf::as_path),
            ));
            std::process::exit(1);
        }
    }
}

/// The reason to show for a build failure. A failure in `start` arrives
/// wrapped in Tauri's own "error encountered during setup hook" text, so this
/// unwraps it to `start`'s plain reason.
fn startup_reason(err: &tauri::Error) -> String {
    match err {
        tauri::Error::Setup(inner) => inner.to_string(),
        other => other.to_string(),
    }
}

/// Creates the folders, starts logging, opens the database and adds the tray.
/// A database that won't open is reported in the window, not fatal.
fn start(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let paths = AppPaths::from_env()?;
    let guard = init_logging(&paths.logs_dir)?;
    // Only the first call can set it, and `start` runs once.
    let _ = LOGS_DIR.set(paths.logs_dir.clone());
    paths.ensure_dirs()?;
    app.manage(LogGuardSlot(Mutex::new(Some(guard))));

    // After logging starts, so an unreadable choice is logged.
    let profile = read_active(&paths);
    let db_path = paths.db_path(profile);
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        profile = profile.name(),
        db = %db_path.display(),
        "starting"
    );

    let (store, open_error) = match Store::open(&db_path) {
        Ok(store) => (Some(store), None),
        Err(err) => {
            tracing::error!(db = %db_path.display(), %err, "could not open the database");
            (None, Some(err.to_string()))
        }
    };
    let stats = store.as_ref().and_then(|s| {
        s.stats()
            .inspect_err(|err| tracing::error!(%err, "could not read the database stats"))
            .ok()
    });
    if let Some(stats) = &stats {
        tracing::info!(?stats, "opened the database");
    }

    // As Twitch's OAuth library advises: never follow a redirect. A Twitch
    // that doesn't answer is given up on, rather than waited for forever.
    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(30))
        .build()?;
    let secrets = Arc::new(CredentialManager);
    let complete = setup_complete(secrets.as_ref(), profile);
    app.manage(AppState {
        paths,
        profile: Mutex::new(profile),
        store: Mutex::new(store),
        open_error: Mutex::new(open_error),
        secrets,
        http,
        sign_in: Mutex::new(None),
        sign_in_running: tauri::async_runtime::Mutex::new(()),
        bot: BotSlot::default(),
    });
    tray::create(app, profile, stats.as_ref(), complete)?;
    Ok(())
}

/// Stops the bot and waits for it to close its connection, closes the
/// database (SQLite checkpoints its WAL on close), then flushes the log.
fn shut_down(app: &AppHandle) {
    bot::stop_on_exit(app);
    if let Some(state) = app.try_state::<AppState>() {
        drop(lock(&state.store).take());
    }
    tracing::info!("shutdown complete");
    if let Some(slot) = app.try_state::<LogGuardSlot>() {
        drop(lock(&slot.0).take());
    }
}

/// Shows, unminimizes and focuses the main window.
pub(crate) fn show_main_window(app: &AppHandle) {
    let Some(window) = app.get_webview_window(MAIN_WINDOW) else {
        return;
    };
    let shown = window
        .show()
        .and_then(|()| window.unminimize())
        .and_then(|()| window.set_focus());
    if let Err(err) = shown {
        tracing::warn!(%err, "could not show the window");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_setup_error_shows_its_own_reason() {
        let inner: Box<dyn std::error::Error> = "environment variable APPDATA is not set".into();
        let err = tauri::Error::Setup(inner.into());
        assert_eq!(
            startup_reason(&err),
            "environment variable APPDATA is not set"
        );
    }

    #[test]
    fn other_errors_show_their_own_text() {
        let err = tauri::Error::WindowNotFound;
        assert_eq!(startup_reason(&err), err.to_string());
    }
}
