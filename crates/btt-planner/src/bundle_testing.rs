//! A timetable bundle with one daily train, for the tests of several modules.
//!
//! The tests of the backends, the fare samples and the prices search the same small bundle. The
//! items are in a module of their own, so that no `tests` module imports from another.

use btt_model::GeoCoordinates;
use btt_timetable::{
    BundleBuilder, BundleStationIndex, LoadedTimetableBundle, ServiceDayBitset, StationInput,
    TrainLabelInput, TripInput, TripStopInput,
};
use chrono::NaiveDate;

/// The name, latitude and longitude of the two stations of the bundle, for a trip that visits
/// them.
pub(crate) const BERLIN_AND_HAMBURG: [(&str, f64, f64); 2] =
    [("Berlin", 52.525, 13.369), ("Hamburg", 53.553, 10.007)];

/// Builds a bundle with an ICE of DB Fernverkehr that leaves Berlin at 08:00 and arrives in
/// Hamburg at 09:50 on each of the seven days from 1 October 2026.
pub(crate) fn berlin_hamburg_bundle() -> LoadedTimetableBundle {
    let mut builder =
        BundleBuilder::new(NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(), 7, 1).unwrap();
    for (name, latitude, longitude) in BERLIN_AND_HAMBURG {
        builder
            .add_station(StationInput {
                name: name.into(),
                coordinates: GeoCoordinates::from_degrees(latitude, longitude).unwrap(),
                time_zone: "Europe/Berlin".into(),
                trainline_station_id: None,
            })
            .unwrap();
    }
    let mut service_days = ServiceDayBitset::default();
    for day in 0..7 {
        service_days.insert(day);
    }
    let stop = |station, time| TripStopInput {
        station: BundleStationIndex(station),
        arrival: time,
        departure: time,
        boarding_allowed: true,
        alighting_allowed: true,
    };
    builder.add_trip(TripInput {
        stops: vec![stop(0, 480), stop(1, 590)],
        service_days,
        train_label: TrainLabelInput {
            category: "ICE".into(),
            number: "1".into(),
            agency: "DB Fernverkehr AG".into(),
            offers_berths: false,
        },
    });
    LoadedTimetableBundle::from_bundle(&builder.build().unwrap()).unwrap()
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the shared bundle.

    use btt_timetable::{BundleStationIndex, BundleTripIndex};

    use crate::bundle_testing::{BERLIN_AND_HAMBURG, berlin_hamburg_bundle};

    /// The one train of the bundle runs between the two stations on each of its seven days.
    #[test]
    fn the_train_runs_on_every_day() {
        let bundle = berlin_hamburg_bundle();
        assert_eq!(bundle.validity_days(), 7);
        let service_days = bundle.trip_service_days(BundleTripIndex(0));
        assert!((0..7).all(|day| service_days.runs_on(day)));
        for (index, (name, _, _)) in (0..).zip(BERLIN_AND_HAMBURG) {
            assert_eq!(bundle.station_name(BundleStationIndex(index)), name);
        }
    }
}
