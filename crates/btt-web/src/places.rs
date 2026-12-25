//! The places that the page names and searches with an online geocoder.
//!
//! The page sends the requests to the geocoder itself. These functions create the addresses of
//! the requests and read the answers, so that the page and the desktop app treat them alike.

use btt_backend::place_naming::has_provisional_name;
use btt_model::{GeoCoordinates, Trip};
use serde_json::{Value, json};
use wasm_bindgen::prelude::*;

use crate::worker::backend;

/// Lists the places of a trip that still have the name made from their coordinates, as JSON.
/// The page looks up the town of each and names the place with it.
///
/// # Errors
///
/// Returns a message when the text is not a trip.
#[wasm_bindgen]
pub fn provisional_places(trip_json: &str) -> Result<String, String> {
    let trip: Trip = serde_json::from_str(trip_json).map_err(|error| error.to_string())?;
    let places: Vec<Value> = trip
        .itinerary
        .trip_places()
        .filter(|place| has_provisional_name(place))
        .map(|place| {
            json!({
                "placeId": place.id,
                "coordinates": place.coordinates,
                "latitude": place.coordinates.latitude.degrees(),
                "longitude": place.coordinates.longitude.degrees(),
            })
        })
        .collect();
    Ok(Value::Array(places).to_string())
}

/// Returns the address of a Photon name search, or `None` for a query that makes no address.
#[wasm_bindgen]
pub fn photon_search_url(query: &str, language: &str) -> Option<String> {
    btt_geo::search_request_url(btt_geo::PUBLIC_PHOTON_BASE_URL, query, language)
}

/// Returns the address of a Photon search by position.
#[wasm_bindgen]
pub fn photon_reverse_url(latitude: f64, longitude: f64, language: &str) -> Option<String> {
    let coordinates = GeoCoordinates::from_degrees(latitude, longitude).ok()?;
    btt_geo::reverse_request_url(btt_geo::PUBLIC_PHOTON_BASE_URL, coordinates, language)
}

/// Reads the answer of a Photon name search and returns, as JSON, the places that the local
/// search for the same query does not find.
///
/// # Errors
///
/// Returns a message when the backend has not started or the text is not a Photon answer.
#[wasm_bindgen]
pub fn online_place_extras(query: &str, body: &str) -> Result<String, String> {
    let online_results = btt_geo::parse_search_answer(body).map_err(|error| error.to_string())?;
    let extras = backend()?.with_place_index(|index| index.online_extras(query, online_results));
    serde_json::to_string(&extras).map_err(|error| error.to_string())
}

/// Reads the answer of a Photon search by position and returns the name of the town.
///
/// # Errors
///
/// Returns a message when the text is not a Photon answer.
#[wasm_bindgen]
pub fn photon_reverse_name(body: &str) -> Result<Option<String>, String> {
    let place = btt_geo::parse_reverse_answer(body).map_err(|error| error.to_string())?;
    Ok(place.map(|place| place.name.to_string()))
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the places of the online geocoder.

    use btt_backend::place_naming::provisional_place_name;
    use btt_model::edit::NewTripPlace;
    use btt_model::{
        GeoCoordinates, PlaceInsertionPoint, StationSearchRadius, Trip, TripEdit, apply_edit,
    };
    use chrono::NaiveDate;
    use serde_json::{Value, json};

    use crate::places::{
        photon_reverse_name, photon_reverse_url, photon_search_url, provisional_places,
    };

    /// The page looks up the town of each place that only has a name made from its coordinates.
    #[test]
    fn places_without_a_town_name_are_listed() {
        let mut trip = Trip::new(
            "Austria".into(),
            NaiveDate::from_ymd_opt(2026, 7, 1).unwrap(),
        );
        let salzburg = GeoCoordinates::from_degrees(47.8, 13.04).unwrap();
        let vienna = GeoCoordinates::from_degrees(48.21, 16.37).unwrap();
        for (name, coordinates) in [
            (provisional_place_name(salzburg), salzburg),
            ("Vienna".into(), vienna),
        ] {
            let edit = TripEdit::AddPlace {
                place: NewTripPlace {
                    name,
                    coordinates,
                    station_search_radius: StationSearchRadius::DEFAULT,
                },
                insert_at: PlaceInsertionPoint::LeastAddedDistance,
            };
            apply_edit(&mut trip, edit).unwrap();
        }
        let salzburg_id = trip.itinerary.trip_places().next().unwrap().id;

        let listed = provisional_places(&serde_json::to_string(&trip).unwrap()).unwrap();

        let listed: Value = serde_json::from_str(&listed).unwrap();
        assert_eq!(
            listed,
            json!([{
                "placeId": salzburg_id,
                "coordinates": salzburg,
                "latitude": 47.8,
                "longitude": 13.04,
            }])
        );
    }

    /// The addresses of the requests are those of the public Photon server.
    #[test]
    fn a_search_has_an_address() {
        let by_name = photon_search_url("Salzburg", "de").unwrap();
        assert!(by_name.starts_with("https://photon.komoot.io/api/?q=Salzburg&"));

        let by_position = photon_reverse_url(48.185_2, 16.376_1, "en");
        assert_eq!(
            by_position.as_deref(),
            Some("https://photon.komoot.io/reverse?lat=48.1852&lon=16.3761&lang=en")
        );
    }

    /// The answer to a search by position gives the name of the town.
    #[test]
    fn an_answer_has_the_town() {
        let answer = r#"{"features": [{
            "geometry": {"coordinates": [16.3761, 48.1852]},
            "properties": {"name": "Wien Hauptbahnhof", "city": "Wien", "country": "Österreich"}
        }]}"#;

        assert_eq!(photon_reverse_name(answer), Ok(Some("Wien".to_owned())));
        assert_eq!(photon_reverse_name(r#"{"features": []}"#), Ok(None));
    }

    /// Input from which the functions make no result.
    mod failures {
        use crate::places::{
            online_place_extras, photon_reverse_name, photon_reverse_url, provisional_places,
        };

        /// Text that is not a trip or not an answer is an error, and a position outside the
        /// globe has no address.
        #[test]
        fn unreadable_input_is_an_error() {
            assert!(provisional_places("{}").is_err());
            assert!(photon_reverse_name("not JSON").is_err());
            assert!(online_place_extras("Wien", "not JSON").is_err());
            assert_eq!(photon_reverse_url(100.0, 0.0, "en"), None);
        }

        /// The extra places of a search need the places of the backend, so the backend must
        /// have started.
        #[test]
        fn extra_places_need_a_started_backend() {
            let extras = online_place_extras("Wien", r#"{"features": []}"#);

            assert_eq!(extras, Err("the backend has not started".to_owned()));
        }
    }

    /// Calls that need a started backend, which needs a JavaScript host.
    #[cfg(target_arch = "wasm32")]
    mod in_a_page {
        use wasm_bindgen_test::wasm_bindgen_test;

        use crate::page_testing::FakePage;
        use crate::places::online_place_extras;
        use crate::worker::start;

        /// An online search returns the places that the local search does not find.
        #[wasm_bindgen_test]
        fn an_online_search_adds_places() {
            let page = FakePage::new();
            start(
                page.send_message(),
                page.save_state(),
                page.save_file(),
                page.save_leg(),
                None,
            )
            .unwrap();
            let answer = r#"{"features": [{
                "geometry": {"coordinates": [13.6493, 47.5622]},
                "properties": {
                    "osm_key": "place", "osm_value": "village", "name": "Hallstatt",
                    "country": "Österreich"
                }
            }]}"#;

            let extras = online_place_extras("Hallstatt", answer).unwrap();

            assert!(extras.contains(r#""name":"Hallstatt""#));
        }
    }
}
