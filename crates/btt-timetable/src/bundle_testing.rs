//! A small timetable on which the tests of several modules run.
//!
//! The builder, the reader and the station index all need stations and trips, so they share one
//! set of them.

use btt_model::GeoCoordinates;
use chrono::NaiveDate;

use crate::builder::{BundleBuilder, StationInput, TrainLabelInput, TripInput, TripStopInput};
use crate::format::{BundleStationIndex, ServiceDayBitset};

/// Returns a station in the German time zone, without a Trainline ID.
pub(crate) fn station(name: &str, latitude: f64, longitude: f64) -> StationInput {
    StationInput {
        name: name.to_owned(),
        coordinates: GeoCoordinates::from_degrees(latitude, longitude)
            .expect("The coordinates are in range."),
        time_zone: "Europe/Berlin".to_owned(),
        trainline_station_id: None,
    }
}

/// Returns a stop at which passengers may board and alight. Times are in minutes since 00:00 UTC.
pub(crate) fn stop(station: BundleStationIndex, arrival: u16, departure: u16) -> TripStopInput {
    TripStopInput {
        station,
        arrival,
        departure,
        boarding_allowed: true,
        alighting_allowed: true,
    }
}

/// Returns the service days from the first day of the window up to a number of days.
pub(crate) fn first_days(count: u16) -> ServiceDayBitset {
    let mut days = ServiceDayBitset::default();
    for day in 0..count {
        days.insert(day);
    }
    days
}

/// Returns the label of an ICE train without berths.
pub(crate) fn ice(number: &str) -> TrainLabelInput {
    TrainLabelInput {
        category: "ICE".to_owned(),
        number: number.to_owned(),
        agency: "DB".to_owned(),
        offers_berths: false,
    }
}

/// Returns a builder for a window of 30 days from 1 October 2026, without stations or trips.
pub(crate) fn empty_builder() -> BundleBuilder {
    let start = NaiveDate::from_ymd_opt(2026, 10, 1).expect("The date exists.");
    BundleBuilder::new(start, 30, 2_026_100_100).expect("The window is valid.")
}

/// A builder with one line from Köln through Frankfurt to München.
pub(crate) struct RhineLine {
    /// The builder, which has the three stations, one trip and one footpath.
    pub builder: BundleBuilder,
    /// Köln Hbf, where the trip starts.
    pub cologne: BundleStationIndex,
    /// Frankfurt (Main) Hbf, from which a footpath of 5 minutes leads to Köln Hbf.
    pub frankfurt: BundleStationIndex,
    /// München Hbf, where the trip ends.
    pub munich: BundleStationIndex,
}

/// Returns the line. Its train, ICE 1, runs on the first 10 days and leaves Köln at 06:00 UTC.
pub(crate) fn rhine_line() -> RhineLine {
    let mut builder = empty_builder();
    let mut add = |name, latitude, longitude| {
        builder
            .add_station(station(name, latitude, longitude))
            .expect("The builder has room for the station.")
    };
    let cologne = add("Köln Hbf", 50.9430, 6.9589);
    let frankfurt = add("Frankfurt (Main) Hbf", 50.1071, 8.6636);
    let munich = add("München Hbf", 48.1402, 11.5586);
    builder.add_footpath(frankfurt, cologne, 5);
    builder.add_trip(TripInput {
        stops: vec![
            stop(cologne, 360, 360),
            stop(frankfurt, 424, 428),
            stop(munich, 620, 620),
        ],
        service_days: first_days(10),
        train_label: ice("1"),
    });
    RhineLine {
        builder,
        cologne,
        frankfurt,
        munich,
    }
}

#[cfg(test)]
mod tests {
    //! The tests build the timetable, so a mistake in it shows up here and not in the tests of
    //! another module.

    use crate::bundle_testing::{
        RhineLine, empty_builder, first_days, ice, rhine_line, station, stop,
    };

    /// The line is a valid bundle with three stations and one trip.
    #[test]
    fn the_line_can_be_built() {
        let RhineLine {
            builder,
            cologne,
            munich,
            ..
        } = rhine_line();
        let bundle = builder.build().unwrap();
        assert_eq!(bundle.stations.len(), 3);
        assert_eq!(bundle.trips.len(), 1);
        assert_ne!(cologne, munich);
    }

    /// The helpers that the line consists of also work alone.
    #[test]
    fn the_helpers_work_alone() {
        let mut builder = empty_builder();
        let station = builder.add_station(station("A", 50.0, 8.0)).unwrap();
        assert_eq!(stop(station, 1, 2).departure, 2);
        assert!(first_days(2).runs_on(1) && !first_days(2).runs_on(2));
        assert_eq!(ice("7").number, "7");
    }
}
