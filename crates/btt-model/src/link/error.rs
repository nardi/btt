//! The reasons for which a link cannot be written or read.
//!
//! Each part of the link format returns the same error type, so the module is separate from all
//! of them.

use thiserror::Error;

/// Why a link could not be written or read.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SnapshotLinkError {
    /// The data ends before the snapshot does.
    #[error("the link ends too early")]
    Truncated,
    /// The data holds something that no snapshot holds.
    #[error("the link is damaged: {0}")]
    Malformed(&'static str),
    /// The check characters do not match, so the link was cut or changed on the way.
    #[error("the link was cut or changed")]
    Cut,
    /// A newer app wrote the snapshot, with a layout this build does not know.
    #[error("the link comes from a newer version, with schema version {0}")]
    NewerSchema(u16),
    /// The snapshot has more than a link can carry.
    #[error("the trip is too big for a link")]
    TooLarge,
}

#[cfg(test)]
mod tests {
    //! The tests show the message of an error, which the app shows to the traveller.

    use crate::link::error::SnapshotLinkError;

    /// The message of an error says what is wrong with the link.
    #[test]
    fn a_message_says_what_is_wrong() {
        assert_eq!(
            SnapshotLinkError::Cut.to_string(),
            "the link was cut or changed"
        );
        assert_eq!(
            SnapshotLinkError::NewerSchema(3).to_string(),
            "the link comes from a newer version, with schema version 3"
        );
    }
}
