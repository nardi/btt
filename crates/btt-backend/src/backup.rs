//! Writing and reading a backup file, which contains every trip and traveller profile of a
//! device and the settings of the interface.
//!
//! A backup has no timetable, no planned journeys and no keys of paired devices, because the app
//! can download or compute the first two again and the keys must not leave the device in a file.

use btt_model::{
    CURRENT_TRIP_SCHEMA_VERSION, CommandError, StoredTrip, Traveller, TravellerId, Trip, TripId,
    trip_from_document_value,
};
use rustc_hash::FxHashSet;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use specta::Type;

/// Value of the `format` field, which separates a backup from other JSON files.
const BACKUP_FORMAT: &str = "btt-backup";

/// Version of the layout of a backup file. A reader rejects a newer version.
const BACKUP_SCHEMA_VERSION: u16 = 1;

/// The settings that the interface stores. The backend only copies them into and out of a
/// backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct BackupSettings {
    /// ISO code of the main currency.
    pub currency: String,
    /// The picked theme, or `None` when the app follows the theme of the system.
    pub theme: Option<String>,
}

/// The contents of a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Backup {
    /// Every trip.
    pub trips: Vec<Trip>,
    /// Every traveller profile.
    pub travellers: Vec<Traveller>,
    /// The settings of the interface.
    pub settings: BackupSettings,
}

/// The JSON layout of a backup file.
#[derive(Serialize, Deserialize)]
struct BackupDocument {
    /// See `BACKUP_FORMAT`.
    format: String,
    /// See `BACKUP_SCHEMA_VERSION`.
    schema_version: u16,
    /// Trip documents with their own schema version, so that each trip upgrades in the same way
    /// as a stored trip.
    trips: Vec<Value>,
    /// Every traveller profile.
    travellers: Vec<Traveller>,
    /// The settings of the interface.
    settings: BackupSettings,
}

/// What a restore changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Type)]
pub struct RestoreSummary {
    /// Number of trips that the restore added.
    pub added_trips: u32,
    /// Number of trips of the backup that the device already had and that did not change.
    pub kept_trips: u32,
    /// Number of traveller profiles that the restore added.
    pub added_travellers: u32,
    /// The settings in the backup, for the interface to apply.
    pub settings: BackupSettings,
}

/// Returns the name of a backup file that was made on `date`.
pub fn backup_file_name(date: chrono::NaiveDate) -> String {
    format!("btt-backup-{date}.json")
}

/// Writes a backup as JSON text.
///
/// # Errors
///
/// Returns an error when a trip cannot be written as JSON.
pub fn write_backup(backup: Backup) -> Result<String, CommandError> {
    let failed = |error: serde_json::Error| CommandError::Sharing {
        message: error.to_string(),
    };
    let trips = backup
        .trips
        .into_iter()
        .map(|trip| {
            serde_json::to_value(StoredTrip {
                schema_version: CURRENT_TRIP_SCHEMA_VERSION,
                trip,
            })
        })
        .collect::<Result<_, _>>()
        .map_err(failed)?;
    serde_json::to_string(&BackupDocument {
        format: BACKUP_FORMAT.to_owned(),
        schema_version: BACKUP_SCHEMA_VERSION,
        trips,
        travellers: backup.travellers,
        settings: backup.settings,
    })
    .map_err(failed)
}

/// Reads the JSON text of a backup file.
///
/// # Errors
///
/// Returns `CommandError::BackupUnreadable` when the text is not a backup, or when a newer
/// version of the app wrote it.
pub fn read_backup(contents: &str) -> Result<Backup, CommandError> {
    let unreadable = |message: String| CommandError::BackupUnreadable { message };
    let document: BackupDocument =
        serde_json::from_str(contents).map_err(|_| unreadable("It is not a BTT backup".into()))?;
    if document.format != BACKUP_FORMAT {
        return Err(unreadable("It is not a BTT backup".into()));
    }
    if document.schema_version > BACKUP_SCHEMA_VERSION {
        return Err(unreadable("A newer version of BTT made it".into()));
    }
    let trips = document
        .trips
        .into_iter()
        .map(trip_from_document_value)
        .collect::<Result<_, _>>()
        .map_err(|error| unreadable(error.to_string()))?;
    Ok(Backup {
        trips,
        travellers: document.travellers,
        settings: document.settings,
    })
}

/// Removes the trips and travellers that the device already has from a backup. A restore adds
/// only the rest, so it never replaces newer data with older data.
///
/// Returns the reduced backup and the summary of the restore.
pub fn select_missing_entries(
    mut backup: Backup,
    existing_trips: impl IntoIterator<Item = TripId>,
    existing_travellers: impl IntoIterator<Item = TravellerId>,
) -> (Backup, RestoreSummary) {
    let count = |length: usize| u32::try_from(length).unwrap_or(u32::MAX);
    let all_trips = backup.trips.len();
    let existing_trips: FxHashSet<TripId> = existing_trips.into_iter().collect();
    let existing_travellers: FxHashSet<TravellerId> = existing_travellers.into_iter().collect();
    backup
        .trips
        .retain(|trip| !existing_trips.contains(&trip.id));
    backup
        .travellers
        .retain(|traveller| !existing_travellers.contains(&traveller.id));
    let summary = RestoreSummary {
        added_trips: count(backup.trips.len()),
        kept_trips: count(all_trips - backup.trips.len()),
        added_travellers: count(backup.travellers.len()),
        settings: backup.settings.clone(),
    };
    (backup, summary)
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;

    /// Returns a backup with one empty trip.
    fn example_backup() -> Backup {
        let start_date = NaiveDate::from_ymd_opt(2027, 1, 9).unwrap();
        Backup {
            trips: vec![Trip::new("Winter".into(), start_date)],
            travellers: Vec::new(),
            settings: BackupSettings {
                currency: "CHF".to_owned(),
                theme: None,
            },
        }
    }

    #[test]
    fn a_written_backup_reads_back() {
        let backup = example_backup();
        let text = write_backup(backup.clone()).unwrap();
        assert_eq!(read_backup(&text).unwrap(), backup);
    }

    #[test]
    fn other_files_and_newer_backups_are_rejected() {
        let text = write_backup(example_backup()).unwrap();
        let newer = text.replace("\"schema_version\":1,", "\"schema_version\":2,");
        for contents in ["{}", "no json", newer.as_str()] {
            assert!(matches!(
                read_backup(contents),
                Err(CommandError::BackupUnreadable { .. })
            ));
        }
    }

    #[test]
    fn a_restore_adds_only_missing_trips() {
        let backup = example_backup();
        let existing = [backup.trips[0].id];
        let (missing, summary) = select_missing_entries(backup, existing, []);
        assert!(missing.trips.is_empty());
        assert_eq!((summary.added_trips, summary.kept_trips), (0, 1));
    }
}
