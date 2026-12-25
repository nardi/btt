//! Starts the desktop app: the log, the plugins, the commands, the data folder and the shared
//! state.
//!
//! The start is separate from the commands because it is the only code that needs the web view
//! runtime of the platform.

use std::io;
use std::path::{Path, PathBuf};

use btt_storage::Storage;
use tauri::Manager;
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;

#[cfg(debug_assertions)]
use crate::bindings::TYPESCRIPT_BINDINGS_PATH;
use crate::bindings::{specta_builder, typescript_exporter};
use crate::log_buffer::RecentLogLines;
use crate::state::AppState;
use crate::{portable, price_learning, price_seed, probe};

/// Environment variable that replaces the app data directory, for development.
const DATA_DIRECTORY_VARIABLE: &str = "BTT_DATA_DIRECTORY";

/// Runs the app until its last window closes.
///
/// # Panics
///
/// Panics when Tauri cannot start, for example because the web view is missing.
pub fn run() {
    // Log lines go to the terminal and, without colour codes, into memory for problem reports.
    let recent_log_lines = RecentLogLines::default();
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .with(tracing_subscriber::fmt::layer())
        .with(
            tracing_subscriber::fmt::layer()
                .with_ansi(false)
                .with_writer(recent_log_lines.clone()),
        )
        .init();

    let specta_builder = specta_builder();
    // Development builds keep the bindings in sync with the Rust types on every start.
    #[cfg(debug_assertions)]
    if let Err(error) = specta_builder.export(typescript_exporter(), TYPESCRIPT_BINDINGS_PATH) {
        tracing::warn!(%error, "could not export TypeScript bindings");
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .invoke_handler(specta_builder.invoke_handler())
        .setup(move |app| {
            specta_builder.mount_events(app);
            // A development override lets a test start with no timetable and no trips, without
            // touching the real data. It must be an absolute path, because the working directory
            // of the app differs between `tauri dev` and an installed app. Without the override,
            // the data location comes from the setting of portable mode.
            let data_directory = match std::env::var_os(DATA_DIRECTORY_VARIABLE) {
                Some(path) => PathBuf::from(path),
                None => prepare_data_directory(
                    &app.path().app_config_dir()?,
                    &app.path().app_data_dir()?,
                )?,
            };
            std::fs::create_dir_all(&data_directory)?;
            let storage = Storage::open(&data_directory.join("btt.sqlite3"))?;
            let state = AppState::new(
                app.handle().clone(),
                storage,
                &data_directory,
                recent_log_lines,
            )?;
            price_learning::replay_observations(&state);
            app.manage(state);
            probe::start(app.handle());
            price_seed::start(app.handle());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("Tauri failed to start");
}

/// Returns the data folder that the saved location settings name. After a change of location, it
/// first copies the data of the old folder into the new one.
fn prepare_data_directory(
    configuration_directory: &Path,
    profile_data_directory: &Path,
) -> io::Result<PathBuf> {
    let settings = portable::load_settings(configuration_directory);
    let data_directory = portable::data_directory(&settings, profile_data_directory)?;
    // The data of a changed location is copied before the database opens.
    portable::apply_pending_move(configuration_directory, &data_directory)?;
    Ok(data_directory)
}

#[cfg(test)]
mod tests {
    //! Demonstrations of how a start prepares the data folder.
    //!
    //! `run` needs the web view runtime of the platform and runs until its last window closes,
    //! so no test calls it.

    use crate::app_testing::TemporaryDirectory;

    /// Without saved settings, the data folder is the one of the user profile.
    #[test]
    fn a_first_start_uses_the_data_folder_of_the_profile() {
        let configuration = TemporaryDirectory::new("app-first-configuration");
        let profile_data = TemporaryDirectory::new("app-first-data");

        let data_directory =
            super::prepare_data_directory(configuration.path(), profile_data.path()).unwrap();

        assert_eq!(data_directory, profile_data.path());
    }

    /// The data of a requested move is in the new folder before the database opens.
    #[test]
    fn a_start_after_a_move_copies_the_data_first() {
        let configuration = TemporaryDirectory::new("app-move-configuration");
        let old_data = TemporaryDirectory::new("app-move-old");
        let profile_data = TemporaryDirectory::new("app-move-new");
        std::fs::write(old_data.path().join("btt.sqlite3"), "trips").unwrap();
        let settings = crate::portable::LocationSettings {
            portable: false,
            answered: true,
            pending_move_from: Some(old_data.path().to_path_buf()),
        };
        crate::portable::save_settings(configuration.path(), &settings).unwrap();

        let data_directory =
            super::prepare_data_directory(configuration.path(), profile_data.path()).unwrap();

        let copied = std::fs::read_to_string(data_directory.join("btt.sqlite3")).unwrap();
        assert_eq!(copied, "trips");
    }
}
