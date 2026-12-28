//! Saving and restoring a backup of every trip and traveller.

// Tauri passes `State` and other arguments by value, which the command signatures must match.
#![allow(clippy::needless_pass_by_value)]

use btt_backend::backup::{
    Backup, BackupSettings, RestoreSummary, backup_file_name, read_backup, select_missing_entries,
    write_backup,
};
use btt_model::CommandError;
use chrono::Utc;
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::state::AppState;

/// Returns every trip and traveller of the database as a backup.
fn read_stored_backup(state: &AppState, settings: BackupSettings) -> Result<Backup, CommandError> {
    let mut trips = Vec::new();
    for summary in state.storage.list_trips()? {
        if let Some(trip) = state.storage.load_trip(summary.trip_id)? {
            trips.push(trip);
        }
    }
    Ok(Backup {
        trips,
        travellers: state.storage.list_travellers()?,
        settings,
    })
}

/// Saves a backup to a file that the traveller picks. Returns the path, or `None` when the
/// traveller cancels.
///
/// # Errors
///
/// Returns an error when the database cannot be read or the file cannot be written.
#[tauri::command]
#[specta::specta]
pub async fn export_backup(
    app: AppHandle,
    state: State<'_, AppState>,
    settings: BackupSettings,
) -> Result<Option<String>, CommandError> {
    let backup = read_stored_backup(&state, settings)?;
    let chosen_path = app
        .dialog()
        .file()
        .set_title("Save backup")
        .set_file_name(backup_file_name(Utc::now().date_naive()))
        .add_filter("BTT backup", &["json"])
        .blocking_save_file()
        .and_then(|file_path| file_path.into_path().ok());
    let Some(path) = chosen_path else {
        return Ok(None);
    };
    std::fs::write(&path, write_backup(backup)?).map_err(|error| CommandError::Sharing {
        message: error.to_string(),
    })?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

/// Adds the trips and travellers of a backup that the database does not have.
///
/// # Errors
///
/// Returns an error when the text is not a backup, when a newer version of the app wrote it, or
/// when an entry cannot be stored.
#[tauri::command]
#[specta::specta]
pub fn restore_backup(
    state: State<'_, AppState>,
    contents: String,
) -> Result<RestoreSummary, CommandError> {
    let backup = read_backup(&contents)?;
    let existing = read_stored_backup(&state, backup.settings.clone())?;
    let (missing, summary) = select_missing_entries(
        backup,
        existing.trips.iter().map(|trip| trip.id),
        existing.travellers.iter().map(|traveller| traveller.id),
    );
    for traveller in missing.travellers {
        state
            .synchronizer
            .save(|session, environment| session.save_traveller(traveller, environment))?;
    }
    for trip in &missing.trips {
        state.synchronizer.save_trip(trip)?;
    }
    Ok(summary)
}
