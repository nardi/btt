//! The errors of the storage.
//!
//! Every operation of the crate returns [`StorageError`]. The app reports it to the user
//! interface as a `btt_model::CommandError`.

use thiserror::Error;

/// Errors from reading or writing storage.
#[derive(Debug, Error)]
pub enum StorageError {
    /// SQLite reported an error.
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    /// The schema could not be brought to the current version.
    #[error("database migration failed: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    /// A JSON document could not be read or written.
    #[error("invalid trip document: {0}")]
    TripDocument(#[from] serde_json::Error),
    /// A trip document has no schema version.
    #[error("trip document has no schema version")]
    MissingSchemaVersion,
    /// A trip document comes from a newer BTT version or is corrupt.
    #[error("trip document has unknown schema version {0}")]
    UnknownSchemaVersion(u16),
    /// A cache entry could not be read or written.
    #[error("invalid cache entry: {0}")]
    CacheEntry(#[from] postcard::Error),
    /// The rides of a live price could not be read or written.
    #[error("invalid rides of a live price: {0}")]
    ObservationRides(serde_json::Error),
}

impl From<StorageError> for btt_model::CommandError {
    fn from(error: StorageError) -> Self {
        Self::Storage {
            message: error.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the storage errors.

    use btt_model::CommandError;

    use crate::error::StorageError;

    /// The user interface gets a storage error with the message of the error.
    #[test]
    fn a_storage_error_becomes_a_command_error_with_its_message() {
        let error = StorageError::UnknownSchemaVersion(9);
        let command_error = CommandError::from(error);
        assert!(matches!(
            command_error,
            CommandError::Storage { message }
                if message == "trip document has unknown schema version 9"
        ));
    }

    /// An error from a library converts to a variant that says which data failed.
    ///
    /// The methods of the storage can then use `?` on a library call.
    #[test]
    fn a_library_error_names_the_data_that_failed() {
        let json_error = serde_json::from_str::<u16>("not JSON").unwrap_err();
        let error = StorageError::from(json_error);
        assert!(error.to_string().starts_with("invalid trip document: "));
        let error = StorageError::from(rusqlite::Error::QueryReturnedNoRows);
        assert!(matches!(error, StorageError::Database(_)));
    }
}
