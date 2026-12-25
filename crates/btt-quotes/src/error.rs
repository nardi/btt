//! Why a quote could not be fetched, and which failures are tried again.
//!
//! Every source returns the same `QuoteError`, so that a caller can tell a site that refuses
//! requests from a search that the site cannot answer. The rule for the one retry is next to
//! the error, because it depends only on the kind of error.

use std::time::Duration;

use thiserror::Error;

/// Why a quote could not be fetched.
#[derive(Debug, Error)]
pub enum QuoteError {
    /// The booking link is not one this source understands.
    #[error("unsupported booking link: {0}")]
    BadLink(String),
    /// The page did not hold the address of the price service.
    #[error("the booking page does not name its price service")]
    NoServiceAddress,
    /// The server refused the request, for example because it blocks automated clients.
    #[error("{url} refused the request with status {status}")]
    Refused {
        /// The address that refused.
        url: String,
        /// The HTTP status.
        status: u16,
    },
    /// Requests are stopped for a while after an earlier failure, so the site is left alone.
    #[error("requests to the site are paused after a failure")]
    Paused,
    /// The network request failed.
    #[error("request failed: {0}")]
    Network(#[from] reqwest::Error),
    /// The service answered with something other than the expected data.
    #[error("unexpected response: {0}")]
    Unexpected(String),
    /// The site could not answer this one search, while it answers others. The site is not
    /// paused for it.
    #[error("the site could not answer the search: {0}")]
    SearchFailed(String),
}

impl QuoteError {
    /// Returns whether the error is likely gone a moment later: a server error, a request
    /// that failed on the way, or a refusal for too many requests. A refusal for the request
    /// itself, such as a 400 or a 403, is not.
    pub fn is_transient(&self) -> bool {
        self.retry_delay().is_some()
    }

    /// Returns how long to wait before trying again after the error, or `None` when trying
    /// again would not help. A site that refuses for too many requests (status 429) needs a
    /// longer rest than one that failed by chance.
    pub fn retry_delay(&self) -> Option<Duration> {
        match self {
            Self::Refused { status: 429, .. } => Some(Duration::from_secs(10)),
            Self::Refused { status, .. } if *status >= 500 => Some(Duration::from_secs(2)),
            Self::Network(_) => Some(Duration::from_secs(2)),
            _ => None,
        }
    }
}

/// Runs a lookup, and runs it once more after a wait when it fails with a transient error.
///
/// A server error, a dropped connection or a refusal for too many requests is often gone a
/// moment later, while a failure pauses the site for a quarter of an hour.
pub(crate) async fn with_one_retry<T, Lookup>(
    mut lookup: impl FnMut() -> Lookup,
) -> Result<T, QuoteError>
where
    Lookup: std::future::Future<Output = Result<T, QuoteError>>,
{
    let result = lookup().await;
    if let Some(delay) = result.as_ref().err().and_then(QuoteError::retry_delay) {
        tokio::time::sleep(delay).await;
        return lookup().await;
    }
    result
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `QuoteError` and for the one retry of a lookup. The retry matters
    //! because a failed lookup pauses a site.

    use std::cell::Cell;

    use crate::error::{QuoteError, with_one_retry};

    /// Returns the refusal of a server with a status.
    fn refused(status: u16) -> QuoteError {
        QuoteError::Refused {
            url: "https://example.com/".to_owned(),
            status,
        }
    }

    /// A lookup that fails once with a server error succeeds on its second run.
    #[tokio::test(start_paused = true)]
    async fn a_server_error_is_tried_again() {
        let runs = Cell::new(0);
        let answer = with_one_retry(|| async {
            runs.set(runs.get() + 1);
            match runs.get() {
                1 => Err(refused(503)),
                run => Ok(run),
            }
        })
        .await;
        assert_eq!(answer.ok(), Some(2));
    }

    /// A lookup that the server refuses for itself runs only once.
    ///
    /// The server would refuse the same request again, so a retry only adds load.
    #[tokio::test]
    async fn a_refused_request_is_not_tried_again() {
        let runs = Cell::new(0);
        let answer: Result<(), QuoteError> = with_one_retry(|| async {
            runs.set(runs.get() + 1);
            Err(refused(403))
        })
        .await;
        assert_eq!(
            answer.unwrap_err().to_string(),
            "https://example.com/ refused the request with status 403"
        );
        assert_eq!(runs.get(), 1);
    }

    /// Only server errors and refusals for too many requests are worth a second attempt.
    #[test]
    fn a_refusal_for_too_many_requests_waits_longer() {
        assert!(refused(500).is_transient());
        assert!(refused(503).is_transient());
        assert!(refused(429).is_transient());
        assert!(refused(429).retry_delay() > refused(500).retry_delay());
        assert!(!refused(400).is_transient());
        assert!(!refused(403).is_transient());
        assert!(!QuoteError::Paused.is_transient());
        assert!(!QuoteError::Unexpected("no trips".to_owned()).is_transient());
    }
}
