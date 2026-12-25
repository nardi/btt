//! Searches and kept answers for the demonstrations of the booking sites.
//!
//! A booking site answers only over the network. These helpers demonstrate a source without a
//! request, through a store that already holds its answer.

use std::sync::Arc;

use chrono::{NaiveDateTime, TimeDelta};

use crate::site::{ConnectionSearch, ConnectionSource, SiteConnection, SiteService};
use crate::store::{MemoryStore, QuoteStore};

/// Returns a search between two station codes from a local time such as `2026-11-20T09:32`,
/// with the station in the time zone UTC+01:00.
pub(crate) fn planned_search(
    origin: &str,
    destination: &str,
    departure: &str,
    train_count: usize,
) -> ConnectionSearch {
    let departure = NaiveDateTime::parse_from_str(departure, "%Y-%m-%dT%H:%M").unwrap();
    ConnectionSearch {
        origin: origin.to_owned(),
        destination: destination.to_owned(),
        departure,
        departure_moment: (departure - TimeDelta::hours(1)).and_utc(),
        train_count: Some(train_count),
    }
}

/// Returns what a service for a source answers to a search when its store holds `kept` for it.
pub(crate) async fn answer_from_store(
    source: impl ConnectionSource,
    search: &ConnectionSearch,
    kept: &[SiteConnection],
) -> Vec<SiteConnection> {
    let store = Arc::new(MemoryStore::default());
    store.save(
        &search.cache_key(source_name(&source)),
        &serde_json::to_string(kept).unwrap(),
    );
    let service = SiteService::new(source, store).unwrap();
    service.connections(search).await.unwrap()
}

/// Returns the name of a source in cache keys.
fn source_name<S: ConnectionSource>(_source: &S) -> &'static str {
    S::NAME
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the helpers that stand in for a booking site.

    use reqwest::Client;

    use crate::error::QuoteError;
    use crate::site::{ConnectionSearch, ConnectionSource, SiteConnection};
    use crate::site_testing::{answer_from_store, planned_search};

    /// A site that fails every request.
    struct UnreachableSite;

    impl ConnectionSource for UnreachableSite {
        const NAME: &'static str = "unreachable";

        async fn fetch(
            &self,
            _client: &Client,
            _search: &ConnectionSearch,
        ) -> Result<Vec<SiteConnection>, QuoteError> {
            Err(QuoteError::Unexpected("a request was sent".to_owned()))
        }
    }

    /// A kept answer is returned without a request to the source.
    #[tokio::test]
    async fn a_kept_answer_needs_no_request() {
        let search = planned_search("A", "B", "2026-11-20T09:32", 1);
        let answer = answer_from_store(UnreachableSite, &search, &[]).await;
        assert!(answer.is_empty());
    }
}
