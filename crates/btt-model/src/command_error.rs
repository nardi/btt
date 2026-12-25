//! The error that every command returns to the frontend.

use chrono::NaiveDate;
use serde::Serialize;
use specta::Type;
use thiserror::Error;

use crate::edit::TripEditError;
use crate::trip::TripId;

/// Errors a command returns to the frontend.
#[derive(Debug, Error, Serialize, Type)]
pub enum CommandError {
    /// No trip with this ID exists.
    #[error("trip {0:?} does not exist")]
    TripNotFound(TripId),
    /// The frontend edited a trip it has not opened.
    #[error("trip {0:?} is not open")]
    TripNotOpen(TripId),
    /// The edit does not fit the trip.
    #[error("invalid edit: {0}")]
    InvalidEdit(TripEditError),
    /// Reading or writing the database failed.
    #[error("storage failed: {message}")]
    Storage {
        /// Description of the failure.
        message: String,
    },
    /// The place search service failed or could not be reached.
    #[error("place search failed: {message}")]
    PlaceSearch {
        /// Description of the failure.
        message: String,
    },
    /// The trip has more journeys than a link can carry.
    #[error("the trip is too big for a link")]
    TripTooLargeForLink,
    /// Writing the link or the trip file failed.
    #[error("sharing failed: {message}")]
    Sharing {
        /// Description of the failure.
        message: String,
    },
    /// A trip file cannot be opened as a trip.
    #[error("the trip file cannot be opened: {message}")]
    TripFileUnreadable {
        /// Description of the failure.
        message: String,
    },
    /// The start date of a trip lies outside the days the timetable covers.
    #[error("the timetable covers {first} to {last}")]
    StartDateOutsideTimetable {
        /// First day the timetable covers.
        first: NaiveDate,
        /// Last day the timetable covers.
        last: NaiveDate,
    },
    /// Downloading or installing a timetable failed.
    #[error("timetable download failed: {message}")]
    Timetable {
        /// Description of the failure.
        message: String,
    },
    /// Saving the data location failed, or the new folder is not writable.
    #[error("changing the data location failed: {message}")]
    DataLocation {
        /// Description of the failure.
        message: String,
    },
}

#[cfg(test)]
mod tests {
    //! The tests show the message of an error and the form in which the frontend receives it.

    use std::num::NonZeroU32;

    use chrono::NaiveDate;

    use crate::command_error::CommandError;
    use crate::edit::TripEditError;
    use crate::itinerary::TripPlaceId;

    /// The message of an error names what failed.
    #[test]
    fn the_message_names_what_failed() {
        let error = CommandError::Storage {
            message: "disk full".into(),
        };
        assert_eq!(error.to_string(), "storage failed: disk full");
        let edit =
            CommandError::InvalidEdit(TripEditError::PlaceHasNoStay(TripPlaceId(NonZeroU32::MIN)));
        assert!(edit.to_string().starts_with("invalid edit: "));
    }

    /// The frontend receives an error as the name of its variant with its data.
    ///
    /// The frontend can then react to a variant without reading the message.
    #[test]
    fn an_error_serializes_as_its_variant() {
        let error = CommandError::Storage {
            message: "disk full".into(),
        };
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            serde_json::json!({ "Storage": { "message": "disk full" } })
        );
        assert_eq!(
            serde_json::to_value(CommandError::TripTooLargeForLink).unwrap(),
            serde_json::json!("TripTooLargeForLink")
        );
    }

    /// A start date outside the timetable names the days that the timetable covers.
    #[test]
    fn a_start_date_outside_the_timetable_names_the_covered_days() {
        let error = CommandError::StartDateOutsideTimetable {
            first: NaiveDate::from_ymd_opt(2026, 1, 1).unwrap(),
            last: NaiveDate::from_ymd_opt(2026, 12, 12).unwrap(),
        };
        assert_eq!(
            error.to_string(),
            "the timetable covers 2026-01-01 to 2026-12-12"
        );
    }
}
