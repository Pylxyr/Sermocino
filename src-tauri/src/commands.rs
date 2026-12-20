//! Tauri commands the status window calls.

use serde::Serialize;
use sermocino_core::store::DbStats;
use tauri::{AppHandle, State};
use tauri_plugin_opener::OpenerExt;

use crate::state::{AppState, lock, profile_name};

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StatusDto {
    profile: &'static str,
    data_dir: String,
    db_path: String,
    logs_dir: String,
    stats: Option<DbStats>,
    error: Option<String>,
}

#[tauri::command]
pub fn get_status(state: State<'_, AppState>) -> StatusDto {
    let (stats, error) = match lock(&state.store).as_ref() {
        Some(store) => match store.stats() {
            Ok(stats) => (Some(stats), None),
            Err(err) => (None, Some(err.to_string())),
        },
        None => (None, lock(&state.open_error).clone()),
    };
    StatusDto {
        profile: profile_name(state.profile),
        data_dir: state.paths.data_dir.display().to_string(),
        db_path: state.paths.db_path(state.profile).display().to_string(),
        logs_dir: state.paths.logs_dir.display().to_string(),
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
