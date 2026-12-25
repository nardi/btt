//! What the booking sites that answer one search with their connections have in common: the
//! search, the connections, and a service that keeps answers for a while and spaces requests
//! out.

use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use chrono::{DateTime, NaiveDateTime, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};

use crate::error::{QuoteError, with_one_retry};
use crate::limiter::RequestLimiter;
use crate::store::QuoteStore;

/// The least time between two searches on one site.
const MINIMUM_INTERVAL: Duration = Duration::from_secs(2);

/// How long searches on a site stop after one fails.
const FAILURE_PAUSE: Duration = Duration::from_mins(15);

/// How long the connections of a search are kept. Prices change with demand, so the time is
/// short.
const QUOTE_LIFETIME: Duration = Duration::from_mins(30);

/// Fetches connections from a booking site, keeps them for a while and spaces its requests out.
pub struct SiteService<S> {
    /// The site.
    source: S,
    /// The HTTP client, which keeps the cookies of the site.
    client: Client,
    /// Keeps the connections of searches.
    store: Arc<dyn QuoteStore>,
    /// Spaces searches out and stops them after a failure.
    limiter: RequestLimiter,
}

impl<S: ConnectionSource> SiteService<S> {
    /// Creates a service for a site that keeps its answers in a store.
    ///
    /// # Errors
    ///
    /// Returns an error when the HTTP client cannot be built.
    pub fn new(source: S, store: Arc<dyn QuoteStore>) -> Result<Self, QuoteError> {
        Ok(Self {
            source,
            client: Client::builder()
                .user_agent(USER_AGENT)
                .timeout(Duration::from_secs(30))
                .cookie_store(true)
                .build()?,
            store,
            limiter: RequestLimiter::new(MINIMUM_INTERVAL, FAILURE_PAUSE),
        })
    }

    /// Returns the connections of a search. A search made in the last half hour is answered
    /// from the store.
    ///
    /// # Errors
    ///
    /// Returns an error when searches are paused after a failure, a request fails or is
    /// refused, or an answer has an unexpected shape. A failure pauses searches for 15 minutes,
    /// except a search that the site could not answer while it answers others.
    pub async fn connections(
        &self,
        search: &ConnectionSearch,
    ) -> Result<Vec<SiteConnection>, QuoteError> {
        let key = search.cache_key(S::NAME);
        if let Some(connections) = self
            .store
            .load(&key, QUOTE_LIFETIME)
            .and_then(|document| serde_json::from_str(&document).ok())
        {
            return Ok(connections);
        }
        if !self.limiter.wait_for_turn().await {
            return Err(QuoteError::Paused);
        }
        let result = with_one_retry(|| self.source.fetch(&self.client, search)).await;
        match &result {
            Ok(connections) => {
                if let Ok(document) = serde_json::to_string(connections) {
                    self.store.save(&key, &document);
                }
            }
            Err(QuoteError::SearchFailed(_)) => {}
            Err(_) => self.limiter.report_failure().await,
        }
        result
    }
}

/// A booking site that answers a search with its connections.
pub trait ConnectionSource: Send + Sync {
    /// Name of the site in cache keys, such as `dsb`.
    const NAME: &'static str;

    /// Asks the site for the connections of a search.
    fn fetch(
        &self,
        client: &Client,
        search: &ConnectionSearch,
    ) -> impl Future<Output = Result<Vec<SiteConnection>, QuoteError>> + Send;
}

/// A search for the connections between two stations of a booking site.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionSearch {
    /// Code of the departure station on the site.
    pub origin: String,
    /// Code of the arrival station on the site.
    pub destination: String,
    /// The planned departure of the first train on the local clock of its station. Sites
    /// search from it, and a site that prices one connection at a time prices this one.
    pub departure: NaiveDateTime,
    /// The same departure as a moment, for sites that search from one.
    pub departure_moment: DateTime<Utc>,
    /// The number of trains of the planned connection, or `None` when the site splits or joins
    /// trains differently from the timetable, so that any number matches.
    pub train_count: Option<usize>,
}

impl ConnectionSearch {
    /// Returns whether a connection leaves at the planned moment with the planned number of
    /// trains.
    pub fn is_planned(&self, connection: &SiteConnection) -> bool {
        connection.departure == self.departure
            && self
                .train_count
                .is_none_or(|count| connection.trains.len() == count)
    }

    /// Returns the key under which the connections of the search are kept on a site.
    pub(crate) fn cache_key(&self, site: &str) -> String {
        format!(
            "{site}:{}:{}:{}:{:?}",
            self.origin, self.destination, self.departure, self.train_count
        )
    }
}

/// A connection a booking site offers, with its lowest prices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SiteConnection {
    /// Departure of the first train on the local clock of its station.
    pub departure: NaiveDateTime,
    /// The trains, such as `IC 835`.
    pub trains: Vec<String>,
    /// The lowest second class price for one adult, or `None` when the site sells none.
    pub second_class_price: Option<f64>,
    /// The lowest first class price for one adult, or `None` when the site sells none.
    pub first_class_price: Option<f64>,
    /// ISO code of the currency of the prices, such as `SEK`.
    pub currency: String,
    /// Whether the site lists the connection as not for sale, such as when it is sold out.
    pub not_for_sale: bool,
}

/// Returns the connection that leaves at the planned moment with the planned number of trains.
pub fn find_connection<'a>(
    connections: &'a [SiteConnection],
    search: &ConnectionSearch,
) -> Option<&'a SiteConnection> {
    connections
        .iter()
        .find(|connection| search.is_planned(connection))
}

/// What the client says about itself, in the generic form the booking sites accept.
pub(crate) const USER_AGENT: &str = concat!(
    "Mozilla/5.0 (compatible; BigTrainTrip/",
    env!("CARGO_PKG_VERSION"),
    ")"
);

/// Returns an error for an answer with a status other than success.
pub(crate) fn check_status(
    response: reqwest::Response,
    url: &str,
) -> Result<reqwest::Response, QuoteError> {
    if response.status().is_success() {
        Ok(response)
    } else {
        Err(QuoteError::Refused {
            url: url.to_owned(),
            status: response.status().as_u16(),
        })
    }
}

/// Returns the smallest of some prices, or `None` when there are none.
pub(crate) fn lowest(prices: impl IntoIterator<Item = f64>) -> Option<f64> {
    prices.into_iter().reduce(f64::min)
}

/// Reads a local date and time such as `2026-11-20T09:32:00+01:00` or `2026-11-20T09:32:00`,
/// keeping the clock time and dropping any offset.
pub(crate) fn local_time(text: &str) -> Option<NaiveDateTime> {
    let clock = text.get(..19)?;
    NaiveDateTime::parse_from_str(clock, "%Y-%m-%dT%H:%M:%S").ok()
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `SiteService` and for what the booking sites have in common.
    //!
    //! A scripted site stands in for a booking site, so that the demonstrations show when the
    //! service sends a request and when it does not.

    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    use chrono::NaiveDateTime;
    use reqwest::Client;

    use crate::error::QuoteError;
    use crate::site::{
        ConnectionSearch, ConnectionSource, SiteConnection, SiteService, find_connection,
        local_time,
    };
    use crate::store::MemoryStore;

    /// What the scripted site answers to one request.
    type Answer = Result<Vec<SiteConnection>, QuoteError>;

    /// A site that gives the next of its answers to each request, and panics when none is left.
    struct ScriptedSite(Mutex<VecDeque<Answer>>);

    impl ConnectionSource for ScriptedSite {
        const NAME: &'static str = "scripted";

        async fn fetch(&self, _client: &Client, _search: &ConnectionSearch) -> Answer {
            let next = self.0.lock().unwrap().pop_front();
            next.expect("The service sent a request that the script does not expect.")
        }
    }

    /// Returns a service for a site with the given answers and an empty store.
    fn service(answers: impl IntoIterator<Item = Answer>) -> SiteService<ScriptedSite> {
        let site = ScriptedSite(Mutex::new(answers.into_iter().collect()));
        SiteService::new(site, Arc::new(MemoryStore::default())).unwrap()
    }

    /// Returns the departure of the planned connection.
    fn departure() -> NaiveDateTime {
        local_time("2026-11-20T09:32:00").unwrap()
    }

    /// Returns a search for a direct connection at the planned departure.
    fn search() -> ConnectionSearch {
        ConnectionSearch {
            origin: "8600626".to_owned(),
            destination: "8600512".to_owned(),
            departure: departure(),
            departure_moment: departure().and_utc(),
            train_count: Some(1),
        }
    }

    /// Returns a connection at the planned departure with the given trains.
    fn connection(trains: &[&str]) -> SiteConnection {
        SiteConnection {
            departure: departure(),
            trains: trains.iter().map(|&train| train.to_owned()).collect(),
            second_class_price: Some(88.0),
            first_class_price: None,
            currency: "DKK".to_owned(),
            not_for_sale: false,
        }
    }

    /// A search that was answered before is answered again without a request.
    #[tokio::test]
    async fn an_answer_is_kept_for_the_same_search() {
        let service = service([Ok(vec![connection(&["IC 835"])])]);
        let first = service.connections(&search()).await.unwrap();
        let second = service.connections(&search()).await.unwrap();
        assert_eq!(first, second);
    }

    /// The planned connection is the one with the planned departure and number of trains.
    #[test]
    fn the_planned_connection_is_found_among_the_answers() {
        let connections = [connection(&["IC 835", "RE 1"]), connection(&["IC 835"])];
        let found = find_connection(&connections, &search());
        assert_eq!(found, Some(&connections[1]));
    }

    /// When the service stops or repeats its requests.
    mod failures {
        use crate::error::QuoteError;
        use crate::site::tests::{connection, search, service};

        /// A failed request stops the requests to the site.
        ///
        /// A site that answers with something unexpected can be about to block the app.
        #[tokio::test(start_paused = true)]
        async fn a_failure_pauses_the_site() {
            let service = service([Err(QuoteError::Unexpected("no trips".to_owned()))]);
            assert!(service.connections(&search()).await.is_err());
            let paused = service.connections(&search()).await;
            assert!(matches!(paused, Err(QuoteError::Paused)));
        }

        /// A search that the site cannot answer does not stop the other searches.
        #[tokio::test(start_paused = true)]
        async fn an_unanswerable_search_does_not_pause_the_site() {
            let service = service([
                Err(QuoteError::SearchFailed("the planner failed".to_owned())),
                Ok(vec![connection(&["IC 835"])]),
            ]);
            assert!(service.connections(&search()).await.is_err());
            assert_eq!(service.connections(&search()).await.unwrap().len(), 1);
        }

        /// A request that meets a server error is sent once more.
        #[tokio::test(start_paused = true)]
        async fn a_server_error_is_tried_again() {
            let refused = QuoteError::Refused {
                url: "https://example.com/".to_owned(),
                status: 502,
            };
            let service = service([Err(refused), Ok(vec![])]);
            assert!(service.connections(&search()).await.unwrap().is_empty());
        }
    }

    /// What the sources of the booking sites share to read an answer.
    mod answers {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        use reqwest::Client;

        use crate::error::QuoteError;
        use crate::site::tests::departure;
        use crate::site::{USER_AGENT, check_status, local_time, lowest};

        /// A refusal by a server becomes an error that names the address and the status.
        #[tokio::test]
        async fn a_refused_request_becomes_an_error() {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/", listener.local_addr().unwrap());
            let server = std::thread::spawn(move || {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 4096]).unwrap();
                stream
                    .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
                    .unwrap();
            });
            let client = Client::builder().no_proxy().build().unwrap();
            let response = client.get(&url).send().await.unwrap();
            let error = check_status(response, &url).unwrap_err();
            assert!(matches!(error, QuoteError::Refused { status: 403, .. }));
            server.join().unwrap();
        }

        /// A time of a booking site keeps the clock of the station, without its offset.
        #[test]
        fn local_times_keep_the_clock_of_the_station() {
            assert_eq!(local_time("2026-11-20T09:32:00+01:00"), Some(departure()));
            assert_eq!(local_time("2026-11-20T09:32:00.000"), Some(departure()));
            assert_eq!(local_time("09:32"), None);
        }

        /// A class without a single price has no lowest price.
        #[test]
        fn the_lowest_price_is_taken() {
            assert_eq!(lowest([37.35, 41.1]), Some(37.35));
            assert_eq!(lowest([]), None);
        }

        /// The booking sites see the name and the version of the app.
        #[test]
        fn the_client_names_the_app() {
            assert!(USER_AGENT.starts_with("Mozilla/5.0 (compatible; BigTrainTrip/"));
            assert!(USER_AGENT.contains(env!("CARGO_PKG_VERSION")));
        }
    }
}
