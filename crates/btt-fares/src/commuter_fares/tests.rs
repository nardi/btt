use btt_model::{EuroCents, GeoCoordinates, PriceKind};
use chrono::NaiveDate;

use super::*;
use crate::{FareData, PriceBook};

/// Returns a ride of an operator between two positions on a day.
fn ride(
    operator: &'static str,
    from: (f64, f64),
    to: (f64, f64),
    date: Option<NaiveDate>,
) -> RideFacts<'static> {
    let position =
        |(latitude, longitude)| Some(GeoCoordinates::from_degrees(latitude, longitude).unwrap());
    RideFacts {
        from_country: Some("US"),
        to_country: Some("US"),
        operator,
        category: "Commuter Rail",
        distance_kilometres: 30.0,
        track_length: None,
        offers_berths: false,
        train: "",
        date,
        from_station: "",
        to_station: "",
        from_region: "",
        from_coordinates: position(from),
        to_coordinates: position(to),
    }
}

/// A table with two zones, weekend fares and no through tickets for `second-line`.
const TEXT: &str = concat!(
    r#"{"operator":"first-line","currency":"USD","source":"First fares","#,
    r#""page":"https://example.org/","as_of":"2026-01-01","allows_changes":true,"#,
    r#""stations":[{"latitude":40.0,"longitude":-75.0,"zone":0},"#,
    r#"{"latitude":40.1,"longitude":-75.0,"zone":1},"#,
    r#"{"latitude":40.2,"longitude":-75.0,"zone":1}],"#,
    r#""fares":[[200,500],[500,300]],"weekend_fares":[[200,400],[400,300]],"#,
    r#""typical_fares":[[10,200],[20,400]]}"#,
    "\n",
    r#"{"operator":"second-line","currency":"CAD","source":"Second fares","#,
    r#""page":"https://example.org/","as_of":null,"allows_changes":false,"#,
    r#""stations":[{"latitude":40.0,"longitude":-75.0,"zone":0},"#,
    r#"{"latitude":40.1,"longitude":-75.0,"zone":1}],"#,
    r#""fares":[[null,600],[600,null]],"typical_fares":[[10,600]]}"#,
);

/// Rates that make the conversion easy to check.
fn rates() -> ExchangeRates {
    let mut rates = FareData::bundled().unwrap().exchange_rates;
    rates.usd_to_eur = 0.5;
    rates.cad_to_eur = 0.25;
    rates
}

#[test]
fn a_through_ticket_covers_a_change_of_train() {
    let fares = CommuterFares::from_jsonl(TEXT, &rates()).unwrap();
    // 2026-12-28 is a Monday.
    let monday = NaiveDate::from_ymd_opt(2026, 12, 28);
    let run = [
        ride("first-line", (40.0, -75.0), (40.1, -75.0), monday),
        ride("first-line", (40.1, -75.0), (40.2, -75.0), monday),
    ];
    let price = fares.price_run(&run).unwrap();
    assert_eq!((price.low, price.high), (EuroCents(250), EuroCents(250)));
    assert_eq!(price.kind, PriceKind::Formula);
    assert_eq!(price.original.unwrap().hundredths, 500);
}

#[test]
fn the_day_selects_the_weekend_fare() {
    let fares = CommuterFares::from_jsonl(TEXT, &rates()).unwrap();
    let price = |date| {
        let run = [ride("first-line", (40.0, -75.0), (40.1, -75.0), date)];
        let price = fares.price_run(&run).unwrap();
        (price.low, price.high, price.kind)
    };
    // 2026-12-27 is a Sunday.
    let sunday = NaiveDate::from_ymd_opt(2026, 12, 27);
    assert_eq!(
        price(sunday),
        (EuroCents(200), EuroCents(200), PriceKind::Formula)
    );
    assert_eq!(
        price(None),
        (EuroCents(200), EuroCents(250), PriceKind::Range)
    );
}

#[test]
fn a_railway_without_through_tickets_adds_the_fares_of_its_trains() {
    let fares = CommuterFares::from_jsonl(TEXT, &rates()).unwrap();
    assert!(fares.requires_ticket_per_train("second-line"));
    assert!(!fares.requires_ticket_per_train("first-line"));
    let run = [
        ride("second-line", (40.0, -75.0), (40.1, -75.0), None),
        ride("second-line", (40.1, -75.0), (40.0, -75.0), None),
    ];
    let price = fares.price_run(&run).unwrap();
    assert_eq!(price.high, EuroCents(300));
}

#[test]
fn a_run_without_a_published_fare_is_left_to_other_sources() {
    let fares = CommuterFares::from_jsonl(TEXT, &rates()).unwrap();
    let elsewhere = ride("first-line", (40.0, -75.0), (41.0, -75.0), None);
    assert!(fares.price_run(&[elsewhere]).is_none());
    let same_zone = ride("second-line", (40.0, -75.0), (40.0, -75.0), None);
    assert!(fares.price_run(&[same_zone]).is_none());
    let mixed = [
        ride("first-line", (40.0, -75.0), (40.1, -75.0), None),
        ride("second-line", (40.1, -75.0), (40.0, -75.0), None),
    ];
    assert!(fares.price_run(&mixed).is_none());
}

#[test]
fn typical_fares_are_interpolated_and_clamped() {
    let fares = CommuterFares::from_jsonl(TEXT, &rates()).unwrap();
    let typical = |kilometres| fares.typical_price_euro("first-line", kilometres).unwrap();
    assert!((typical(5.0) - 1.0).abs() < 1e-9);
    assert!((typical(15.0) - 1.5).abs() < 1e-9);
    assert!((typical(90.0) - 2.0).abs() < 1e-9);
    assert!(fares.typical_price_euro("third-line", 5.0).is_none());
}

#[test]
fn the_bundled_fares_price_a_known_ride() {
    let data = FareData::bundled().unwrap();
    let book = PriceBook::from_data(&data);
    // From South Station in Boston to Providence.
    let run = [ride(
        "mbta",
        (42.352_271, -71.055_242),
        (41.829_300, -71.413_300),
        NaiveDate::from_ymd_opt(2026, 12, 28),
    )];
    let price = book.price_run(&run);
    assert_eq!(price.kind, PriceKind::Formula);
    assert_eq!(price.original.unwrap().hundredths, 1225);
}
