//! Tauri commands the status window calls.

use serde::Serialize;
use sermocino_core::profile::{Profile, write_active};
use sermocino_core::store::{DbStats, Store, StoreError, and_list, set_aside};
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::state::{AppState, lock};
use crate::tray;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusDto {
    profile: Profile,
    data_dir: String,
    db_path: String,
    logs_dir: String,
    backups_dir: String,
    stats: Option<DbStats>,
    error: Option<String>,
}

#[tauri::command]
pub fn get_status(state: State<'_, AppState>) -> StatusDto {
    let profile = lock(&state.profile);
    let store = lock(&state.store);
    status_of(&state, *profile, store.as_ref())
}

/// The status of `profile` with `store` open (or not). The caller holds the
/// profile and store locks, so both belong together.
fn status_of(state: &AppState, profile: Profile, store: Option<&Store>) -> StatusDto {
    let (stats, error) = match store {
        Some(store) => match store.stats() {
            Ok(stats) => (Some(stats), None),
            Err(err) => (None, Some(err.to_string())),
        },
        None => (None, lock(&state.open_error).clone()),
    };
    StatusDto {
        profile,
        data_dir: state.paths.data_dir.display().to_string(),
        db_path: state.paths.db_path(profile).display().to_string(),
        logs_dir: state.paths.logs_dir.display().to_string(),
        backups_dir: state.paths.backups_dir().display().to_string(),
        stats,
        error,
    }
}

/// Opens the data folder in Explorer.
#[tauri::command]
pub fn open_data_folder(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let dir = &state.paths.data_dir;
    let dir = dir
        .to_str()
        .ok_or_else(|| format!("the data folder path can't be opened: {}", dir.display()))?;
    app.opener()
        .open_path(dir, None::<&str>)
        .map_err(|err| format!("could not open the data folder: {err}"))
}

/// Moves a database that won't open (and its `-wal` and `-shm` files) into
/// the backups folder, then opens a fresh one in its place. Returns the moved
/// file's new path.
#[tauri::command]
pub fn recover_database(app: AppHandle, state: State<'_, AppState>) -> Result<String, String> {
    // Held throughout, so the profile can't switch and nothing else can open
    // the database meanwhile.
    let profile = lock(&state.profile);
    let mut store = lock(&state.store);
    if store.is_some() {
        return Err("the database is open, so there's nothing to recover".to_owned());
    }

    let db_path = state.paths.db_path(*profile);
    let stamp = jiff::ZonedDateTime::now()
        .strftime("%Y%m%d-%H%M%S")
        .to_string();
    let moved = set_aside(&db_path, &state.paths.backups_dir(), &stamp).map_err(|err| {
        tracing::error!(db = %db_path.display(), %err, "could not set the database aside");
        let reason = move_failure(&err);
        if matches!(err, StoreError::NotPutBack { .. }) {
            // Kept on the card too, so where the files are survives the dialog.
            *lock(&state.open_error) = Some(reason.clone());
        }
        reason
    })?;

    let fresh = Store::open(&db_path).map_err(|err| {
        tracing::error!(db = %db_path.display(), %err, "the fresh database did not open");
        // The reason on screen is now about the new file, not the moved one.
        *lock(&state.open_error) = Some(err.to_string());
        format!("moved the database, but the new one didn't open: {err}")
    })?;
    let stats = fresh
        .stats()
        .inspect_err(|err| tracing::error!(%err, "could not read the database stats"))
        .ok();
    tracing::info!(moved = %moved.display(), ?stats, "started with a fresh database");

    *store = Some(fresh);
    *lock(&state.open_error) = None;
    drop(store);
    tray::refresh(&app, *profile, stats.as_ref());
    Ok(moved.display().to_string())
}

/// Switches to `profile`: stops the bot, remembers the profile for the next
/// start, closes the current database and opens that profile's own. A
/// database that won't open is reported in the status, as at startup; the
/// switch still happens.
#[tauri::command]
pub async fn switch_profile(
    app: AppHandle,
    state: State<'_, AppState>,
    profile: Profile,
) -> Result<StatusDto, String> {
    // Held throughout, so the bot can't start meanwhile for either profile.
    let mut bot = state.bot.0.lock().await;
    let current = *lock(&state.profile);
    if current != profile {
        // Before anything else: the session closes before the other
        // profile's database and sign-ins load, so two never overlap.
        crate::bot::stop_in(&app, &mut bot).await;
    }
    let status = switch_to(&app, &state, profile);
    drop(bot);
    crate::bot::refresh_setup(&app);
    status
}

/// The switch itself, with the bot stopped.
fn switch_to(app: &AppHandle, state: &AppState, profile: Profile) -> Result<StatusDto, String> {
    let mut current = lock(&state.profile);
    let mut store = lock(&state.store);
    if *current == profile {
        return Ok(status_of(state, profile, store.as_ref()));
    }

    // Saved first: if it fails, nothing has changed yet.
    write_active(&state.paths, profile).map_err(|err| {
        tracing::error!(profile = profile.name(), %err, "could not save the profile choice");
        format!("couldn't switch to the {} profile: {err}", profile.name())
    })?;
    // Closed before the other database opens, so the two are never open at once.
    drop(store.take());

    let db_path = state.paths.db_path(profile);
    let (opened, open_error) = match Store::open(&db_path) {
        Ok(opened) => (Some(opened), None),
        Err(err) => {
            tracing::error!(db = %db_path.display(), %err, "could not open the database");
            (None, Some(err.to_string()))
        }
    };
    *store = opened;
    *lock(&state.open_error) = open_error;
    tracing::info!(
        from = current.name(),
        to = profile.name(),
        db = %db_path.display(),
        "switched profile"
    );
    *current = profile;

    let status = status_of(state, profile, store.as_ref());
    drop(store);
    drop(current);
    tray::refresh(app, profile, status.stats.as_ref());
    Ok(status)
}

/// Why setting the database aside failed. When files were left in the backups
/// folder, says which, and where and under what name each goes back.
fn move_failure(err: &StoreError) -> String {
    let StoreError::NotPutBack { stranded, .. } = err else {
        return format!("couldn't move the database: {err}");
    };
    let folder = stranded
        .first()
        .and_then(|f| f.home.parent())
        .map(|dir| dir.display().to_string())
        .unwrap_or_default();
    let names = and_list(
        stranded
            .iter()
            .map(|f| f.home.file_name().unwrap_or_default().display()),
    );
    let it = if stranded.len() == 1 { "it" } else { "them" };
    format!(
        "couldn't move the database: {err}; move {it} back into {folder} and rename {it} to {names}, then try again"
    )
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::path::PathBuf;

    use sermocino_core::store::StrandedFile;

    use super::*;

    #[test]
    fn a_plain_move_failure_gives_the_reason() {
        let err = StoreError::Io(io::Error::other("the file is in use"));
        assert_eq!(
            move_failure(&err),
            "couldn't move the database: file error: the file is in use"
        );
    }

    fn stranded(now: &str, home: &str) -> StrandedFile {
        StrandedFile {
            now: PathBuf::from(now),
            home: PathBuf::from(home),
        }
    }

    #[test]
    fn a_stranded_file_is_named_with_its_original_name() {
        let err = StoreError::NotPutBack {
            cause: io::Error::other("the file is in use"),
            stranded: vec![stranded(
                r"C:\Data\backups\sermocino-test-set-aside-20261220-101500.db",
                r"C:\Data\sermocino-test.db",
            )],
        };
        assert_eq!(
            move_failure(&err),
            r"couldn't move the database: the file is in use, and C:\Data\backups\sermocino-test-set-aside-20261220-101500.db couldn't be moved back; move it back into C:\Data and rename it to sermocino-test.db, then try again"
        );
    }

    #[test]
    fn stranded_files_are_named_in_order() {
        let err = StoreError::NotPutBack {
            cause: io::Error::other("the file is in use"),
            stranded: vec![
                stranded(r"C:\Data\backups\s-set-aside-1.db", r"C:\Data\s.db"),
                stranded(r"C:\Data\backups\s-set-aside-1.db-wal", r"C:\Data\s.db-wal"),
            ],
        };
        assert_eq!(
            move_failure(&err),
            r"couldn't move the database: the file is in use, and C:\Data\backups\s-set-aside-1.db and C:\Data\backups\s-set-aside-1.db-wal couldn't be moved back; move them back into C:\Data and rename them to s.db and s.db-wal, then try again"
        );
    }
}
