//! `TicketPriceSource`, the interface of a source that prices a single ticket, and `RideFacts`,
//! which describes one ride to a source.
//!
//! The interface is apart from the price book, so that a source does not depend on the book that
//! lists it.

use btt_model::{Price, RideDescription, RunDescription};
use chrono::NaiveDate;

/// Prices a run of consecutive rides that one ticket covers.
pub trait TicketPriceSource: Send + Sync {
    /// Returns the price of one ticket for the whole run, or `None` when the source does not
    /// know the run, and the next source gets to try.
    fn price_run(&self, run: &[RideFacts<'_>]) -> Option<Price>;
}

/// What a price source needs to know about one ride.
#[derive(Debug, Clone, Copy)]
pub struct RideFacts<'a> {
    /// Country of the boarding station as a two-letter code, if known.
    pub from_country: Option<&'a str>,
    /// Country of the alighting station, if known.
    pub to_country: Option<&'a str>,
    /// The operator as the app names it, such as `db-fernverkehr`. Empty when not known.
    pub operator: &'a str,
    /// Category of the train, such as "ICE".
    pub category: &'a str,
    /// Length of the ride along its line, in kilometres.
    pub distance_kilometres: f64,
    /// Whether the train has couchettes or sleepers.
    pub offers_berths: bool,
    /// The train as category and number, such as `ICE 848`. Empty when not known.
    pub train: &'a str,
    /// The day the train leaves, if known.
    pub date: Option<NaiveDate>,
}

impl<'a> RideFacts<'a> {
    /// Returns the facts of a ride as a live price request describes it. The day is not known
    /// from the ride alone.
    pub fn of_description(ride: &'a RideDescription) -> Self {
        Self {
            from_country: ride.from_country.as_deref(),
            to_country: ride.to_country.as_deref(),
            operator: &ride.operator,
            category: &ride.category,
            distance_kilometres: f64::from(ride.distance_metres) / 1000.0,
            offers_berths: ride.offers_berths,
            train: &ride.train,
            date: None,
        }
    }

    /// Returns the facts of the rides of a run as a live price request describes it, with the
    /// day of the first departure on every ride.
    pub fn of_run(run: &'a RunDescription) -> Vec<Self> {
        run.rides
            .iter()
            .map(|ride| Self {
                date: Some(run.local_departure.date()),
                ..Self::of_description(ride)
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for `TicketPriceSource` and `RideFacts`.
    //!
    //! `PerKilometre` is a small source that shows what a source receives.

    use btt_model::{EuroCents, Price, PriceKind, PriceSource, RideDescription, RunDescription};
    use chrono::{NaiveDate, NaiveTime};

    use crate::price_source::{RideFacts, TicketPriceSource};

    /// A source that charges 10 cents for each kilometre of the run.
    struct PerKilometre;

    impl TicketPriceSource for PerKilometre {
        fn price_run(&self, run: &[RideFacts<'_>]) -> Option<Price> {
            if run.is_empty() {
                return None;
            }
            let kilometres: f64 = run.iter().map(|ride| ride.distance_kilometres).sum();
            let price = EuroCents::from_euro(kilometres * 0.1);
            Some(Price {
                low: price,
                high: price,
                kind: PriceKind::Formula,
                source: PriceSource {
                    name: "Per kilometre".into(),
                    note: "10 cents for each kilometre.".into(),
                    as_of: None,
                    page: None,
                },
                original: None,
            })
        }
    }

    /// Returns a run of two rides, as a live price request describes it.
    fn run() -> RunDescription {
        let ride = |distance_metres| RideDescription {
            operator: "oebb".into(),
            category: "RJX".into(),
            from_country: Some("AT".into()),
            to_country: None,
            distance_metres,
            offers_berths: false,
            train: "RJX 162".into(),
        };
        RunDescription {
            from_station: "Wien Hbf".into(),
            to_station: "Bregenz".into(),
            local_departure: NaiveDate::from_ymd_opt(2026, 3, 1)
                .unwrap()
                .and_time(NaiveTime::MIN),
            rides: vec![ride(120_000), ride(30_000)],
        }
    }

    /// A source prices all rides of one ticket together.
    #[test]
    fn a_source_prices_the_rides_of_one_ticket_together() {
        let run = run();
        let price = PerKilometre.price_run(&RideFacts::of_run(&run)).unwrap();
        assert_eq!(price.low, EuroCents::from_euro(15.0));
        assert!(PerKilometre.price_run(&[]).is_none());
    }

    /// The facts of a run have the day of its first departure on every ride.
    ///
    /// A single ride description has no day.
    #[test]
    fn the_day_of_a_ride_comes_from_its_run() {
        let run = run();
        let day = run.local_departure.date();
        assert!(
            RideFacts::of_run(&run)
                .iter()
                .all(|ride| ride.date == Some(day))
        );
        let facts = RideFacts::of_description(&run.rides[0]);
        assert_eq!(facts.date, None);
        assert!((facts.distance_kilometres - 120.0).abs() < f64::EPSILON);
    }
}
