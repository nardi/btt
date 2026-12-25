//! Small timetable bundles for the tests of this crate, so that a test states its trains and
//! footpaths in a few lines.

use std::num::NonZeroU8;
use std::ops::Range;

use btt_model::GeoCoordinates;
use btt_timetable::{
    BundleBuilder, BundleStationIndex, LoadedTimetableBundle, ServiceDayBitset, StationInput,
    TrainLabelInput, TripInput, TripStopInput,
};
use chrono::NaiveDate;

use crate::search::{CandidateStation, MinutesSinceBundleStart, RaptorLegQuery};

/// `TestTrip` is a train of a test timetable, as its stations, its departure from the first one
/// in minutes and the minutes from each station to the next.
pub(crate) type TestTrip = (Vec<u32>, u16, Vec<u16>);

/// `test_bundle` builds a bundle of `station_count` stations and two days.
///
/// Each trip runs on the first day and does not wait at its stops. Each footpath is given as its
/// start station, its end station and its minutes.
pub(crate) fn test_bundle(
    station_count: u32,
    trips: &[TestTrip],
    footpaths: &[(u32, u32, u16)],
) -> LoadedTimetableBundle {
    let mut builder =
        BundleBuilder::new(NaiveDate::from_ymd_opt(2026, 10, 1).unwrap(), 2, 1).unwrap();
    for index in 0..station_count {
        builder
            .add_station(StationInput {
                name: format!("S{index}"),
                coordinates: GeoCoordinates::from_degrees(50.0, 8.0).unwrap(),
                time_zone: "UTC".to_owned(),
                trainline_station_id: None,
            })
            .unwrap();
    }
    for &(from, to, minutes) in footpaths {
        builder.add_footpath(BundleStationIndex(from), BundleStationIndex(to), minutes);
    }
    let mut first_day = ServiceDayBitset::default();
    first_day.insert(0);
    for (stations, first_departure, segments) in trips {
        let mut time = *first_departure;
        let stops = stations
            .iter()
            .enumerate()
            .map(|(position, &station)| {
                if position > 0 {
                    time += segments[position - 1];
                }
                TripStopInput {
                    station: BundleStationIndex(station),
                    arrival: time,
                    departure: time,
                    boarding_allowed: true,
                    alighting_allowed: true,
                }
            })
            .collect();
        builder.add_trip(TripInput {
            stops,
            service_days: first_day,
            train_label: TrainLabelInput {
                category: String::new(),
                number: String::new(),
                agency: String::new(),
                offers_berths: false,
            },
        });
    }
    LoadedTimetableBundle::from_bundle(&builder.build().unwrap()).unwrap()
}

/// `candidate` is a station that is `minutes` away from the departure or arrival place.
pub(crate) fn candidate(station: u32, minutes: u16) -> CandidateStation {
    CandidateStation {
        station: BundleStationIndex(station),
        time_to_place_minutes: minutes,
    }
}

/// `leg_query` asks for journeys that leave within `window`, with at least 5 minutes for each
/// change of trains and at most 4 trains.
pub(crate) fn leg_query<'a>(
    departure_candidates: &'a [CandidateStation],
    arrival_candidates: &'a [CandidateStation],
    window: Range<u32>,
) -> RaptorLegQuery<'a> {
    RaptorLegQuery {
        departure_candidates,
        arrival_candidates,
        departure_window: MinutesSinceBundleStart(window.start)
            ..MinutesSinceBundleStart(window.end),
        minimum_transfer_minutes: 5,
        maximum_train_rides: NonZeroU8::new(4).unwrap(),
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the test timetables.

    use btt_timetable::{BundleStationIndex, RaptorRouteIndex};

    use crate::bundle_testing::{TestTrip, candidate, leg_query, test_bundle};

    /// A bundle has the stations, the trains and the footpaths that the test states.
    #[test]
    fn a_bundle_has_the_stated_network() {
        let trip: TestTrip = (vec![0, 1], 100, vec![30]);
        let bundle = test_bundle(3, &[trip], &[(1, 2, 7)]);
        assert_eq!(bundle.station_count(), 3);
        let route = bundle.route(RaptorRouteIndex(0));
        assert_eq!(bundle.stop_event(&route, 0, 1).arrival.0, 130);
        let footpath = bundle.footpaths_from(BundleStationIndex(1)).next().unwrap();
        assert_eq!(footpath.duration_minutes, 7);
    }

    /// A query has the candidate stations and the window that the test states.
    #[test]
    fn a_query_has_the_stated_places() {
        let from = [candidate(0, 5)];
        let to = [candidate(1, 10)];
        let query = leg_query(&from, &to, 0..200);
        assert_eq!(query.departure_candidates[0].time_to_place_minutes, 5);
        assert_eq!(query.arrival_candidates[0].station, BundleStationIndex(1));
        assert_eq!(query.departure_window.end.0, 200);
    }
}
