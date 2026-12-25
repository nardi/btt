//! Client for the Photon geocoder, which searches OpenStreetMap places by name and by position.

use std::num::NonZeroU32;

use btt_model::{GeoCoordinates, PlaceSearchResult};
use governor::{DefaultDirectRateLimiter, Quota, RateLimiter};
use serde::Deserialize;
use smallvec::SmallVec;
use smol_str::SmolStr;
use thiserror::Error;

/// Public Photon server run by Komoot.
pub const PUBLIC_PHOTON_BASE_URL: &str = "https://photon.komoot.io";

/// Largest number of results a search returns.
const SEARCH_RESULT_LIMIT: u8 = 8;

/// OpenStreetMap tags a forward search keeps. Photon combines several `osm_tag` filters with
/// "or", so results are settlements or railway stations.
const SEARCH_OSM_TAG_FILTERS: [&str; 6] = [
    "place:city",
    "place:town",
    "place:village",
    "place:suburb",
    "railway:station",
    "railway:halt",
];

/// Search results, which rarely number more than `SEARCH_RESULT_LIMIT`.
pub type PlaceSearchResults = SmallVec<[PlaceSearchResult; 8]>;

/// Errors from a Photon request.
#[derive(Debug, Error)]
pub enum PhotonError {
    /// The request failed or the server answered with an error status.
    #[error("Photon request failed: {0}")]
    Request(#[from] reqwest::Error),
}

/// Sends searches to a Photon server, at most one request per second.
pub struct PhotonClient {
    /// HTTP client with the BTT user agent.
    http_client: reqwest::Client,
    /// Root URL of the Photon server, without a trailing slash.
    base_url: String,
    /// Keeps the request rate within the public server's usage policy.
    rate_limiter: DefaultDirectRateLimiter,
}

impl PhotonClient {
    /// Creates a client for a Photon server.
    ///
    /// `user_agent` should name BTT, its version and the project URL, as the public server
    /// asks.
    ///
    /// # Errors
    ///
    /// Returns an error when the HTTP client cannot be built.
    pub fn new(base_url: &str, user_agent: &str) -> Result<Self, PhotonError> {
        let http_client = reqwest::Client::builder().user_agent(user_agent).build()?;
        Ok(Self {
            http_client,
            base_url: base_url.trim_end_matches('/').to_owned(),
            rate_limiter: RateLimiter::direct(Quota::per_second(NonZeroU32::MIN)),
        })
    }

    /// Searches settlements and railway stations by name.
    ///
    /// `language` is a two-letter code such as "en" or "de". Photon falls back to local names
    /// for languages it does not support.
    ///
    /// # Errors
    ///
    /// Returns an error when the request fails or the answer cannot be parsed.
    pub async fn search(
        &self,
        query: &str,
        language: &str,
    ) -> Result<PlaceSearchResults, PhotonError> {
        let url = format!("{}/api/", self.base_url);
        self.fetch(
            &url,
            &search_parameters(query, language),
            ResultNaming::ObjectName,
        )
        .await
    }

    /// Finds the place closest to a position.
    ///
    /// # Errors
    ///
    /// Returns an error when the request fails or the answer cannot be parsed.
    pub async fn reverse(
        &self,
        coordinates: GeoCoordinates,
        language: &str,
    ) -> Result<Option<PlaceSearchResult>, PhotonError> {
        let url = format!("{}/reverse", self.base_url);
        let results = self
            .fetch(
                &url,
                &reverse_parameters(coordinates, language),
                ResultNaming::SettlementFirst,
            )
            .await?;
        Ok(results.into_iter().next())
    }

    /// Waits for the rate limiter, sends a request and parses the answer.
    async fn fetch(
        &self,
        url: &str,
        parameters: &[(String, String)],
        naming: ResultNaming,
    ) -> Result<PlaceSearchResults, PhotonError> {
        self.rate_limiter.until_ready().await;
        let feature_collection: PhotonFeatureCollection = self
            .http_client
            .get(url)
            .query(parameters)
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        Ok(place_search_results(feature_collection, naming))
    }
}

/// Returns the query parameters of a name search.
fn search_parameters(query: &str, language: &str) -> Vec<(String, String)> {
    let mut parameters = vec![
        ("q".to_owned(), query.to_owned()),
        ("limit".to_owned(), SEARCH_RESULT_LIMIT.to_string()),
        ("lang".to_owned(), language.to_owned()),
    ];
    parameters.extend(
        SEARCH_OSM_TAG_FILTERS
            .iter()
            .map(|filter| ("osm_tag".to_owned(), (*filter).to_owned())),
    );
    parameters
}

/// Returns the query parameters of a search by position.
fn reverse_parameters(coordinates: GeoCoordinates, language: &str) -> Vec<(String, String)> {
    vec![
        ("lat".to_owned(), coordinates.latitude.degrees().to_string()),
        (
            "lon".to_owned(),
            coordinates.longitude.degrees().to_string(),
        ),
        ("lang".to_owned(), language.to_owned()),
    ]
}

/// Returns the address of a name search, for callers that send the request themselves, such as
/// the page of the web app.
pub fn search_request_url(base_url: &str, query: &str, language: &str) -> Option<String> {
    let url = format!("{}/api/", base_url.trim_end_matches('/'));
    reqwest::Url::parse_with_params(&url, search_parameters(query, language))
        .ok()
        .map(String::from)
}

/// Returns the address of a search by position, for callers that send the request themselves.
pub fn reverse_request_url(
    base_url: &str,
    coordinates: GeoCoordinates,
    language: &str,
) -> Option<String> {
    let url = format!("{}/reverse", base_url.trim_end_matches('/'));
    reqwest::Url::parse_with_params(&url, reverse_parameters(coordinates, language))
        .ok()
        .map(String::from)
}

/// Reads the answer to a name search.
///
/// # Errors
///
/// Returns an error when the text is not a Photon answer.
pub fn parse_search_answer(body: &str) -> Result<PlaceSearchResults, serde_json::Error> {
    let feature_collection: PhotonFeatureCollection = serde_json::from_str(body)?;
    Ok(place_search_results(
        feature_collection,
        ResultNaming::ObjectName,
    ))
}

/// Reads the answer to a search by position and returns the place it names, if any.
///
/// # Errors
///
/// Returns an error when the text is not a Photon answer.
pub fn parse_reverse_answer(body: &str) -> Result<Option<PlaceSearchResult>, serde_json::Error> {
    let feature_collection: PhotonFeatureCollection = serde_json::from_str(body)?;
    Ok(
        place_search_results(feature_collection, ResultNaming::SettlementFirst)
            .into_iter()
            .next(),
    )
}

/// Which Photon property names a result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ResultNaming {
    /// The name of the found object, which a name search matched.
    ObjectName,
    /// The settlement the object lies in. The object closest to a clicked point is often a
    /// street or a building, while the traveller thinks of the town.
    SettlementFirst,
}

/// A Photon answer, which is a `GeoJSON` feature collection.
#[derive(Debug, Deserialize)]
struct PhotonFeatureCollection {
    features: Vec<PhotonFeature>,
}

#[derive(Debug, Deserialize)]
struct PhotonFeature {
    geometry: PhotonPointGeometry,
    properties: PhotonProperties,
}

#[derive(Debug, Deserialize)]
struct PhotonPointGeometry {
    /// Longitude and latitude, in `GeoJSON` order.
    coordinates: [f64; 2],
}

/// The properties BTT reads. Photon sends more, which serde ignores.
#[derive(Debug, Deserialize)]
struct PhotonProperties {
    name: Option<SmolStr>,
    city: Option<SmolStr>,
    state: Option<SmolStr>,
    country: Option<SmolStr>,
}

/// Turns Photon features into search results. Features without a name or with coordinates out
/// of range are skipped.
fn place_search_results(
    feature_collection: PhotonFeatureCollection,
    naming: ResultNaming,
) -> PlaceSearchResults {
    feature_collection
        .features
        .into_iter()
        .filter_map(|feature| {
            let [longitude, latitude] = feature.geometry.coordinates;
            let coordinates = GeoCoordinates::from_degrees(latitude, longitude).ok()?;
            let properties = feature.properties;
            let name = match naming {
                ResultNaming::ObjectName => properties.name?,
                ResultNaming::SettlementFirst => properties.city.clone().or(properties.name)?,
            };
            // The city is only context when it differs from the name, as for a station.
            let city = properties.city.filter(|city| *city != name);
            let context_parts = [city, properties.state, properties.country];
            let context = context_parts
                .iter()
                .flatten()
                .map(SmolStr::as_str)
                .collect::<Vec<_>>();
            Some(PlaceSearchResult {
                name,
                context: context.join(", ").into(),
                coordinates,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the Photon client and for its separate steps.
    //!
    //! The desktop app sends its requests through `PhotonClient`. The page of the web app sends
    //! its own requests, so it uses only the functions that create an address and read an answer.

    use btt_model::GeoCoordinates;

    use crate::photon::{
        PUBLIC_PHOTON_BASE_URL, PhotonClient, PlaceSearchResults, parse_reverse_answer,
        parse_search_answer, reverse_request_url, search_request_url,
    };

    /// An answer with a city, a station in that city and a village without a name.
    const WIEN_ANSWER: &str = r#"{
        "type": "FeatureCollection",
        "features": [
            {
                "type": "Feature",
                "geometry": { "type": "Point", "coordinates": [16.3725042, 48.2083537] },
                "properties": {
                    "osm_key": "place", "osm_value": "city", "name": "Wien",
                    "country": "Österreich", "state": "Wien", "countrycode": "AT"
                }
            },
            {
                "type": "Feature",
                "geometry": { "type": "Point", "coordinates": [16.3761, 48.1852] },
                "properties": {
                    "osm_key": "railway", "osm_value": "station", "name": "Wien Hauptbahnhof",
                    "city": "Wien", "country": "Österreich", "state": "Wien"
                }
            },
            {
                "type": "Feature",
                "geometry": { "type": "Point", "coordinates": [16.0, 48.0] },
                "properties": { "osm_key": "place", "osm_value": "village" }
            }
        ]
    }"#;

    /// A search by name asks for settlements and stations.
    ///
    /// Without the filters, Photon also returns streets and shops, which are not travel
    /// destinations.
    #[test]
    fn search_address_contains_the_query_and_the_filters() {
        let url = search_request_url(PUBLIC_PHOTON_BASE_URL, "Bad Gastein", "de").unwrap();
        assert!(url.starts_with("https://photon.komoot.io/api/?q=Bad+Gastein&"));
        assert!(url.contains("lang=de"));
        assert!(url.contains("osm_tag=place%3Acity"));
        assert!(url.contains("osm_tag=railway%3Astation"));
    }

    /// The answer to a search by name keeps the name of each object that Photon found.
    ///
    /// The context tells places with the same name apart. The village has no name to show, so
    /// it is not in the results.
    #[test]
    fn search_answer_has_the_found_objects() {
        let results: PlaceSearchResults = parse_search_answer(WIEN_ANSWER).unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].name, "Wien");
        assert_eq!(results[0].context, "Wien, Österreich");
        assert_eq!(results[1].name, "Wien Hauptbahnhof");
        assert_eq!(results[1].context, "Wien, Wien, Österreich");
        assert_eq!(results[1].coordinates.latitude.microdegrees(), 48_185_200);
    }

    /// A search by position asks for the object closest to the coordinates.
    #[test]
    fn reverse_address_contains_the_position() {
        let coordinates = GeoCoordinates::from_degrees(48.185_2, 16.376_1).unwrap();
        let url = reverse_request_url(PUBLIC_PHOTON_BASE_URL, coordinates, "en").unwrap();
        assert_eq!(
            url,
            "https://photon.komoot.io/reverse?lat=48.1852&lon=16.3761&lang=en"
        );
    }

    /// The answer to a search by position has the name of the settlement.
    ///
    /// A traveller who clicks near a station thinks of the town, so the station
    /// "Wien Hauptbahnhof" becomes "Wien".
    #[test]
    fn reverse_answer_has_the_settlement() {
        let station_answer = r#"{
            "features": [{
                "geometry": { "coordinates": [16.3761, 48.1852] },
                "properties": {
                    "name": "Wien Hauptbahnhof", "city": "Wien", "country": "Österreich"
                }
            }]
        }"#;
        let place = parse_reverse_answer(station_answer).unwrap().unwrap();
        assert_eq!(place.name, "Wien");
        assert_eq!(place.context, "Österreich");
    }

    /// Sends one real request to the public server.
    ///
    /// Run it with `cargo test -- --ignored`.
    #[tokio::test]
    #[ignore = "sends a request to the public Photon server"]
    async fn searches_public_server() {
        let client = PhotonClient::new(PUBLIC_PHOTON_BASE_URL, "BTT tests").unwrap();
        let results = client.search("Salzburg", "en").await.unwrap();
        assert!(
            results
                .iter()
                .any(|result| result.name.contains("Salzburg"))
        );
    }

    /// Requests and answers that fail.
    mod failures {
        use crate::photon::{PhotonClient, PhotonError, parse_reverse_answer, parse_search_answer};

        /// The client returns an error when no server answers, for example without a network
        /// connection.
        #[tokio::test]
        async fn unreachable_server() {
            // No server listens on port 1 of the local machine.
            let client = PhotonClient::new("http://127.0.0.1:1/", "BTT tests").unwrap();
            let PhotonError::Request(error) = client.search("Wien", "en").await.unwrap_err();
            assert!(error.is_connect());
        }

        /// A position without a place nearby has no result, which is not an error.
        #[test]
        fn no_place_nearby() {
            assert_eq!(parse_reverse_answer(r#"{"features": []}"#).unwrap(), None);
        }

        /// A text that is not a Photon answer, such as an error page, is an error.
        #[test]
        fn error_page() {
            assert!(parse_search_answer("<html></html>").is_err());
        }
    }
}
