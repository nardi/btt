//! Prices from DSB, dsb.dk, for trips inside Denmark.
//!
//! The search of the site's domestic journey planner answers plain requests that carry the
//! site's own `Origin`. One request takes the UIC numbers of two stations and a departure time,
//! and returns the next trips with every offer for them.

use reqwest::Client;
use serde_json::{Value, json};

use crate::error::QuoteError;
use crate::site::{
    ConnectionSearch, ConnectionSource, SiteConnection, check_status, local_time, lowest,
};

/// The address of the search.
const SEARCH_URL: &str = "https://www.dsb.dk/api/domestic/v1/search/";

/// The origin of the site's own pages, which the search requires.
const ORIGIN: &str = "https://www.dsb.dk";

/// DSB, read with plain requests.
#[derive(Debug, Default)]
pub struct Dsb;

/// Builds the search that the site's page sends, for trips from the planned departure on.
pub(crate) fn request(search: &ConnectionSearch) -> Value {
    let location = |code: &str| {
        let number: u64 = code.parse().unwrap_or_default();
        json!({
            "name": code,
            "type": "STOP",
            "id": format!("A=1@L={code}@"),
            "transports": [],
            "zones": [],
            "stopId": number,
        })
    };
    json!({
        "offerCollection": {
            "anonymousPassengerSpecifications": [
                { "travelerType": "TT_ADULT", "externalRef": "passenger_1" }
            ],
            "offerSearchCriteria": {
                "requestedOfferParts": ["ADMISSION"],
                "requestedOfferTypes": ["OT_ORANGE", "OT_ORANGEFRI", "OT_SINGLE"],
                "customerGroups": ["B2C"],
            },
        },
        "tripSearch": {
            "strategy": {
                "departureLocation": location(&search.origin),
                "arrivalLocation": location(&search.destination),
                "departureTime": search
                    .departure_moment
                    .format("%Y-%m-%dT%H:%M:00.000Z")
                    .to_string(),
                "searchStrategy": "STRATEGY_DEPARTURE_TIME",
                "tripsBefore": 0,
                "tripsAfter": 3,
            },
            "meansOfTransportationClasses": [
                "INTERCITY_TRAIN", "INTERCITY_EXPRESS_TRAIN", "REGIONAL_TRAIN", "OTHER_TRAINS",
                "S_TRAIN",
            ],
            "flags": {
                "polyline": false,
                "polylineBeforeAfter": false,
                "realTimeInformation": false,
                "turnByTurnNavigation": false,
            },
        },
    })
}

/// Reads the trips and the lowest price of each class from an answer of the search.
///
/// # Errors
///
/// Returns an error when the answer has no list of trips.
pub(crate) fn parse_connections(response: &Value) -> Result<Vec<SiteConnection>, QuoteError> {
    let trips = response
        .pointer("/value/tripOffers")
        .and_then(Value::as_array)
        .ok_or_else(|| QuoteError::Unexpected("no trips in the answer".to_owned()))?;
    Ok(trips
        .iter()
        .filter_map(|trip| {
            let legs: Vec<&Value> = trip
                .pointer("/trip/tripLegs")?
                .as_array()?
                .iter()
                .filter(|leg| leg.get("type").and_then(Value::as_str) == Some("PUBLIC_TRANSPORT"))
                .collect();
            let departure = legs
                .first()?
                .pointer("/stops/0/plannedTimeAndTrackInfo/departureTime")?
                .as_str()
                .and_then(local_time)?;
            let trains = legs
                .iter()
                .filter_map(|leg| {
                    leg.pointer("/transports/0/name")?
                        .as_str()
                        .map(str::to_owned)
                })
                .collect();
            let offers: Vec<&Value> = trip
                .get("offers")
                .and_then(Value::as_array)
                .map(|offers| {
                    offers
                        .iter()
                        .filter(|offer| {
                            offer.pointer("/status/category").and_then(Value::as_str)
                                == Some("SELLABLE")
                        })
                        .collect()
                })
                .unwrap_or_default();
            let price_of = |offer: &Value| {
                let amount = offer
                    .pointer("/offerSummary/minimalPrice/amount")?
                    .as_f64()?;
                let scale = offer
                    .pointer("/offerSummary/minimalPrice/scale")?
                    .as_i64()?;
                Some(amount / 10_f64.powi(i32::try_from(scale).ok()?))
            };
            let class_price = |standard: bool| {
                lowest(offers.iter().filter_map(|offer| {
                    let class = offer
                        .pointer("/offerSummary/overallServiceClass/type")
                        .and_then(Value::as_str);
                    ((class == Some("STANDARD")) == standard)
                        .then(|| price_of(offer))
                        .flatten()
                }))
            };
            Some(SiteConnection {
                departure,
                trains,
                second_class_price: class_price(true),
                first_class_price: class_price(false),
                currency: "DKK".to_owned(),
                not_for_sale: offers.is_empty(),
            })
        })
        .collect())
}

impl ConnectionSource for Dsb {
    const NAME: &'static str = "dsb";

    async fn fetch(
        &self,
        client: &Client,
        search: &ConnectionSearch,
    ) -> Result<Vec<SiteConnection>, QuoteError> {
        let response = client
            .get(SEARCH_URL)
            .query(&[("input", request(search).to_string())])
            .header("accept", "application/json")
            .header("origin", ORIGIN)
            .send()
            .await?;
        parse_connections(&check_status(response, SEARCH_URL)?.json().await?)
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `Dsb`, on answers in the shape that the site sends.

    use serde_json::{Value, json};

    use crate::dsb::{Dsb, parse_connections, request};
    use crate::site::find_connection;
    use crate::site_testing::{answer_from_store, planned_search};

    /// Returns a trimmed answer of the search with one trip and the given offers.
    fn answer(offers: &Value) -> Value {
        let leg = |kind: &str, time: &str, name: &str| {
            json!({
                "type": kind,
                "stops": [{ "plannedTimeAndTrackInfo": { "departureTime": time } }],
                "transports": [{ "name": name }],
            })
        };
        json!({ "value": { "tripOffers": [{
            "trip": { "tripLegs": [
                leg("WALK", "2026-11-20T09:20:00+01:00", "Walk"),
                leg("PUBLIC_TRANSPORT", "2026-11-20T09:32:00+01:00", "IC 835"),
            ] },
            "offers": offers,
        }] } })
    }

    /// Returns an offer in a class, with its price in hundredths of a krone.
    fn offer(class: &str, status: &str, amount: u32) -> Value {
        json!({
            "status": { "category": status },
            "offerSummary": {
                "overallServiceClass": { "type": class },
                "minimalPrice": { "amount": amount, "scale": 2 },
            },
        })
    }

    /// An answer gives the cheapest sellable price of each class for the planned train.
    #[tokio::test]
    async fn an_answer_gives_the_cheapest_price_of_each_class() {
        let offers = json!([
            offer("STANDARD", "SELLABLE", 14_900),
            offer("STANDARD", "SELLABLE", 8_800),
            offer("STANDARD", "UNSELLABLE", 100),
            offer("FIRST", "SELLABLE", 22_000),
        ]);
        let connections = parse_connections(&answer(&offers)).unwrap();
        let search = planned_search("8600626", "8600512", "2026-11-20T09:32", 1);
        // A service for DSB answers the same search from its store.
        let kept = answer_from_store(Dsb, &search, &connections).await;
        let found = find_connection(&kept, &search).unwrap();
        assert_eq!(found.trains, ["IC 835"]);
        assert_eq!(found.second_class_price, Some(88.0));
        assert_eq!(found.first_class_price, Some(220.0));
        assert_eq!(found.currency, "DKK");
    }

    /// The search names the stations by their UIC numbers and the departure in UTC.
    #[test]
    fn the_search_names_the_stations_and_the_departure() {
        let sent = request(&planned_search("8600626", "8600512", "2026-11-20T09:32", 1));
        let strategy = &sent["tripSearch"]["strategy"];
        assert_eq!(strategy["departureLocation"]["stopId"], 8_600_626);
        assert_eq!(strategy["arrivalLocation"]["stopId"], 8_600_512);
        assert_eq!(strategy["departureTime"], "2026-11-20T08:32:00.000Z");
    }

    /// A trip without a sellable offer is listed as not for sale.
    #[test]
    fn a_trip_without_offers_is_not_for_sale() {
        let connections = parse_connections(&answer(&json!([]))).unwrap();
        assert!(connections[0].not_for_sale);
        assert_eq!(connections[0].second_class_price, None);
    }

    /// An answer without a list of trips is an error.
    #[test]
    fn an_answer_without_trips_is_an_error() {
        assert!(parse_connections(&json!({})).is_err());
    }
}
