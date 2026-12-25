//! Contains the commands with which the frontend checks, downloads and describes the timetable.
//!
//! The commands connect the shared state of the app to `TimetableUpdates`, which contains the
//! checks and the downloads. They are separate from it because the shared state contains
//! `TimetableUpdates`, and the commands use the shared state.

// Tauri passes `State` and other arguments by value, which the command signatures must match.
#![allow(clippy::needless_pass_by_value)]

use btt_backend::timetable_status::{
    DownloadProgress, FeedCredit, OperatorEndDate, TimetableStatus,
};
use btt_model::CommandError;
use tauri::State;
use tauri::ipc::Channel;

use crate::commands::today_utc;
use crate::state::AppState;

/// Key of the setting that turns the check for a newer timetable on startup on or off.
const CHECKS_SETTING_KEY: &str = "timetable_checks_enabled";

/// Returns whether the check for a newer timetable on startup is on. It is on until the user
/// turns it off.
fn checks_enabled(state: &AppState) -> bool {
    state
        .storage
        .setting(CHECKS_SETTING_KEY)
        .ok()
        .flatten()
        .is_none_or(|value| value != "false")
}

/// Returns the listed operators whose trains stop before the timetable does, ordered by name.
/// The list is empty when the app has no timetable.
#[tauri::command]
#[specta::specta]
pub fn operator_end_dates(state: State<'_, AppState>) -> Vec<OperatorEndDate> {
    state
        .current_backend()
        .map(|backend| {
            backend
                .operator_ends()
                .iter()
                .map(|end| OperatorEndDate {
                    name: end.name.to_string(),
                    country: end.country.to_string(),
                    last_departure_date: end.last_departure_date,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// Returns the feeds of the timetable the planner uses, ordered by name, for the about screen.
/// The list is empty when the app has no timetable.
#[tauri::command]
#[specta::specta]
pub fn timetable_feeds(state: State<'_, AppState>) -> Vec<FeedCredit> {
    let mut feeds: Vec<FeedCredit> = state
        .current_backend()
        .map(|backend| {
            backend
                .feed_attributions()
                .into_iter()
                .map(|(name, license, url)| FeedCredit {
                    name: name.to_owned(),
                    license: license.to_owned(),
                    url: url.to_owned(),
                })
                .collect()
        })
        .unwrap_or_default();
    feeds.sort_by(|left, right| left.name.cmp(&right.name));
    feeds
}

/// Returns what the app knows about its timetable, without any request.
#[tauri::command]
#[specta::specta]
pub fn timetable_status(state: State<'_, AppState>) -> TimetableStatus {
    state.timetable_updates.status(
        state.installed_bundle().as_ref(),
        checks_enabled(&state),
        today_utc(),
    )
}

/// Asks the server for the list of timetables and returns the status with the answer. A failed
/// request does not fail the command. The status carries the reason instead.
///
/// Async, so the request does not block the window.
#[tauri::command]
#[specta::specta]
pub async fn check_timetable(state: State<'_, AppState>) -> Result<TimetableStatus, CommandError> {
    state.timetable_updates.check().await;
    Ok(timetable_status(state))
}

/// Downloads the newest timetable and reports its progress through `progress`. The planner uses
/// it for the trips that open afterwards.
///
/// Async, so the download does not block the window.
#[tauri::command]
#[specta::specta]
pub async fn download_timetable(
    state: State<'_, AppState>,
    progress: Channel<DownloadProgress>,
) -> Result<TimetableStatus, CommandError> {
    let version = state
        .timetable_updates
        .download_newest(today_utc(), env!("CARGO_PKG_VERSION"), &mut |update| {
            // The channel only fails when the window has closed, and then nobody needs the update.
            let _ = progress.send(update);
        })
        .await
        .map_err(|error| CommandError::Timetable {
            message: error.to_string(),
        })?;
    state.activate_bundle(version).await?;
    Ok(timetable_status(state))
}

/// Turns the check for a newer timetable on startup on or off.
#[tauri::command]
#[specta::specta]
pub fn set_timetable_checks(state: State<'_, AppState>, enabled: bool) -> Result<(), CommandError> {
    state
        .storage
        .set_setting(CHECKS_SETTING_KEY, if enabled { "true" } else { "false" })?;
    Ok(())
}
