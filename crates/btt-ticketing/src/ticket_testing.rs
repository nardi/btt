//! The fare data and rides that the tests of several modules share.
//!
//! The ticket planning tests and the optimizer tests price the same kind of rides from the
//! same data. The items are in a module of their own, so that neither `tests` module imports
//! from the other.

use std::num::NonZeroU32;

use btt_fares::FareData;
use btt_model::{GeoCoordinates, TicketStrategy, TrainLabel, TripPlaceId, UnixTimeMinutes};
use chrono::NaiveDate;

use crate::rides::RideInput;

/// Builds a ride on a day of July 2026 that arrives on the same day, unless it has berths.
pub(crate) fn ride(
    day: u32,
    countries: (&str, &str),
    category: &str,
    kilometres: f64,
    offers_berths: bool,
) -> RideInput {
    RideInput {
        leg_arrival_place_id: TripPlaceId(NonZeroU32::MIN),
        train_label: TrainLabel {
            category: category.into(),
            number: "1".into(),
            operator: "".into(),
            agency: "".into(),
        },
        from_name: "From".into(),
        to_name: "To".into(),
        from_coordinates: GeoCoordinates::from_degrees(0.0, 0.0).unwrap(),
        to_coordinates: GeoCoordinates::from_degrees(0.0, 0.0).unwrap(),
        departure_time: UnixTimeMinutes(day * 1440),
        arrival_time: UnixTimeMinutes(day * 1440 + 300),
        time_zone: "Europe/Vienna".into(),
        departure_date: date(day),
        departure_clock: chrono::NaiveTime::from_hms_opt(8, 0, 0).unwrap(),
        arrival_date: date(day + u32::from(offers_berths)),
        from_country: Some(countries.0.into()),
        to_country: Some(countries.1.into()),
        distance_kilometres: kilometres,
        offers_berths,
        layout_links: Vec::new(),
    }
}

/// Returns the date that is `day` days after 1 July 2026.
pub(crate) fn date(day: u32) -> NaiveDate {
    NaiveDate::from_ymd_opt(2026, 7, 1).unwrap() + chrono::Days::new(u64::from(day))
}

/// Returns the bundled fare data, which is read once for all tests. The station tables take a while to parse.
pub(crate) fn fare_data() -> &'static FareData {
    static DATA: std::sync::OnceLock<FareData> = std::sync::OnceLock::new();
    DATA.get_or_init(|| FareData::bundled().unwrap())
}

/// Returns the total of a strategy in euro cents, with each item at the middle of its price
/// range.
pub(crate) fn middle_total(strategy: &TicketStrategy) -> u64 {
    strategy
        .items
        .iter()
        .map(|item| u64::from(item.price.middle().0))
        .sum()
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the shared helpers.

    use btt_fares::PriceBook;
    use btt_model::{AgeGroup, TicketPreferences, TravelClass};

    use crate::optimizer::{Problem, Settings};
    use crate::ticket_testing::{date, fare_data, middle_total, ride};

    /// The middle total of a strategy lies between its lowest and highest total.
    #[test]
    fn the_middle_total_is_within_the_total() {
        let rides = [ride(0, ("AT", "AT"), "RJX", 300.0, false)];
        let data = fare_data();
        let book = PriceBook::from_data(data);
        let preferences = TicketPreferences::default();
        let settings = Settings {
            class: TravelClass::Second,
            age_group: AgeGroup::Adult,
            residence_country: None,
            preferences: &preferences,
            purchase_date: date(0),
            today: date(0),
            single_ticket_percent: 100,
        };
        let strategies = Problem::new(&rides, data, &book, &settings).strategies();
        let total = &strategies[0].total;
        let middle = middle_total(&strategies[0]);
        assert!(middle > 0);
        assert!((u64::from(total.low.0)..=u64::from(total.high.0)).contains(&middle));
    }

    /// A ride with berths arrives on the day after its departure.
    #[test]
    fn a_night_train_arrives_after_the_day_it_leaves() {
        let ride = ride(3, ("AT", "DE"), "NJ", 800.0, true);
        assert_eq!(ride.departure_date, date(3));
        assert_eq!(ride.arrival_date, date(4));
    }
}
