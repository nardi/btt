//! Why a build fails.
//!
//! `BuildError` holds the error of each step, so that the steps and the binary that runs them
//! return one type. `NetexError` is here too, because `BuildError` holds it and the NeTEx reader
//! returns `BuildError`.

use btt_timetable::{BundleBuildError, BundleLoadError};
use thiserror::Error;

use crate::config::ConfigError;
use crate::database::DatabaseError;
use crate::download::DownloadError;
use crate::feed_archive::FeedArchiveError;

/// Errors from any build step.
#[derive(Debug, Error)]
pub enum BuildError {
    /// The configuration is invalid.
    #[error(transparent)]
    Config(#[from] ConfigError),
    /// A download failed.
    #[error(transparent)]
    Download(#[from] DownloadError),
    /// A database statement failed.
    #[error(transparent)]
    Database(#[from] DatabaseError),
    /// A feed ZIP could not be read.
    #[error(transparent)]
    FeedArchive(#[from] FeedArchiveError),
    /// A NeTEx feed could not be read.
    #[error(transparent)]
    Netex(#[from] NetexError),
    /// The bundle builder rejected the input.
    #[error("bundle: {0}")]
    BundleBuild(#[from] BundleBuildError),
    /// The bundle could not be written or read back.
    #[error(transparent)]
    BundleLoad(#[from] BundleLoadError),
    /// A file could not be written.
    #[error("file: {0}")]
    Io(#[from] std::io::Error),
}

impl From<duckdb::Error> for BuildError {
    fn from(error: duckdb::Error) -> Self {
        Self::Database(DatabaseError::DuckDb(error))
    }
}

/// Errors from reading a NeTEx file.
#[derive(Debug, Error)]
pub enum NetexError {
    /// The ZIP holds no XML file.
    #[error("the NeTEx archive {0} holds no XML file")]
    NoXmlFile(String),
    /// The ZIP could not be read.
    #[error("NeTEx archive: {0}")]
    Archive(#[from] zip::result::ZipError),
    /// The XML is not well-formed.
    #[error("NeTEx XML: {0}")]
    Xml(#[from] quick_xml::Error),
    /// An attribute could not be read.
    #[error("NeTEx attribute: {0}")]
    Attribute(#[from] quick_xml::events::attributes::AttrError),
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the errors of a build.

    use crate::error::{BuildError, NetexError};

    /// An error of a build step converts to a `BuildError` that keeps the message of the step.
    #[test]
    fn a_step_error_keeps_its_message() {
        let error = BuildError::from(NetexError::NoXmlFile("feed.zip".to_owned()));
        assert_eq!(
            error.to_string(),
            "the NeTEx archive feed.zip holds no XML file"
        );
    }

    /// A DuckDB error is a database error of the build.
    ///
    /// The build steps can then use `?` on a DuckDB call.
    #[test]
    fn a_duckdb_error_is_a_database_error() {
        let error = BuildError::from(duckdb::Error::QueryReturnedNoRows);
        assert!(matches!(error, BuildError::Database(_)));
        assert!(error.to_string().starts_with("DuckDB: "));
    }
}
