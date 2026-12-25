//! A timetable, a trip and a planned leg that the tests of several modules share.
//!
//! The modules price, report and describe the same kind of planned data. The items are in a
//! module of their own, so that no `tests` module imports from another one. PKP Intercity trains
//! run from Warsaw to Kraków every two hours, on each day of the timetable.

use std::sync::{Arc, OnceLock};

use btt_fares::FareData;
use btt_model::edit::NewTripPlace;
use btt_model::{
    GeoCoordinates, LegPlan, LegPlanningResult, PlaceInsertionPoint, StationSearchRadius, Trip,
    TripEdit, TripPlaceId, apply_edit,
};
use btt_planner::{NoPrice, TimetableBundleRouter, leg_planning_inputs};
use btt_timetable::format::{BundleStationIndex, ServiceDayBitset};
use btt_timetable::{
    BundleBuilder, FeedAttributionInput, LoadedTimetableBundle, StationInput, TrainLabelInput,
    TripInput, TripStopInput,
};
use chrono::NaiveDate;

/// The first day of the timetable, which is also the start date of the trip.
pub(crate) const FIRST_DAY: NaiveDate = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();

/// The number of days that the timetable covers.
pub(crate) const TIMETABLE_DAYS: u16 = 30;

/// The version of the timetable.
pub(crate) const TIMETABLE_VERSION: u32 = 2_026_070_101;

/// Returns a router that plans on the timetable. It is built once for all tests, because the
/// time zone boundaries take a while to parse.
pub(crate) fn build_timetable_router() -> Arc<TimetableBundleRouter<NoPrice>> {
    static ROUTER: OnceLock<Arc<TimetableBundleRouter<NoPrice>>> = OnceLock::new();
    Arc::clone(ROUTER.get_or_init(|| {
        let mut builder = BundleBuilder::new(FIRST_DAY, TIMETABLE_DAYS, TIMETABLE_VERSION).unwrap();
        for (name, latitude, longitude) in [
            ("Warszawa Centralna", 52.228_8, 21.003_2),
            ("Kraków Główny", 50.067_2, 19.947_4),
        ] {
            builder
                .add_station(StationInput {
                    name: name.into(),
                    coordinates: GeoCoordinates::from_degrees(latitude, longitude).unwrap(),
                    time_zone: "Europe/Warsaw".into(),
                    trainline_station_id: None,
                })
                .unwrap();
        }
        let mut every_day = ServiceDayBitset::default();
        for day in 0..TIMETABLE_DAYS {
            every_day.insert(day);
        }
        // The times are minutes after midnight.
        for departure in (360..=1080).step_by(120) {
            let stop = |station, time| TripStopInput {
                station: BundleStationIndex(station),
                arrival: time,
                departure: time,
                boarding_allowed: true,
                alighting_allowed: true,
            };
            builder.add_trip(TripInput {
                stops: vec![stop(0, departure), stop(1, departure + 140)],
                service_days: every_day,
                train_label: TrainLabelInput {
                    category: "IC".into(),
                    number: departure.to_string(),
                    agency: "PKP Intercity".into(),
                    offers_berths: false,
                },
            });
        }
        builder.add_attribution(FeedAttributionInput {
            feed_name: "pl_PKP".into(),
            license: "CC0-1.0".into(),
            url: "https://example.org/feed".into(),
        });
        let bundle = LoadedTimetableBundle::from_bundle(&builder.build().unwrap()).unwrap();
        Arc::new(TimetableBundleRouter::from_loaded(
            bundle,
            Arc::default(),
            NoPrice,
        ))
    }))
}

/// Creates a trip that goes from Warsaw to Kraków on the first day of the timetable.
pub(crate) fn create_trip_to_krakow() -> Trip {
    let mut trip = Trip::new("Poland".into(), FIRST_DAY);
    for (name, latitude, longitude) in [("Warsaw", 52.23, 21.01), ("Kraków", 50.06, 19.94)] {
        let edit = TripEdit::AddPlace {
            place: NewTripPlace {
                name: name.into(),
                coordinates: GeoCoordinates::from_degrees(latitude, longitude).unwrap(),
                station_search_radius: StationSearchRadius::DEFAULT,
            },
            insert_at: PlaceInsertionPoint::LeastAddedDistance,
        };
        apply_edit(&mut trip, edit).unwrap();
    }
    trip
}

/// Plans the first leg of a trip and returns the place at which it arrives with its plan.
pub(crate) fn plan_first_leg(trip: &Trip) -> (TripPlaceId, Box<LegPlan>) {
    let arrival_place_id = trip.itinerary.legs().next().unwrap().arrival_place.id;
    let input = leg_planning_inputs(trip).into_iter().next().unwrap();
    let result = build_timetable_router().plan_leg(&input.input, || false);
    let LegPlanningResult::Found(plan) = result else {
        panic!("The leg has a journey, but the planner found {result:?}.");
    };
    (arrival_place_id, plan)
}

/// Returns the fare data of the apps, which is read once for all tests. The station tables take
/// a while to parse.
pub(crate) fn load_fare_data() -> Arc<FareData> {
    static DATA: OnceLock<Arc<FareData>> = OnceLock::new();
    Arc::clone(DATA.get_or_init(|| Arc::new(FareData::bundled().unwrap())))
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the shared data.

    use crate::planning_testing::{
        FIRST_DAY, TIMETABLE_DAYS, TIMETABLE_VERSION, build_timetable_router,
        create_trip_to_krakow, load_fare_data, plan_first_leg,
    };

    /// The leg of the trip has a journey on a train of the timetable.
    #[test]
    fn the_trip_has_a_journey() {
        let trip = create_trip_to_krakow();

        let (arrival_place_id, plan) = plan_first_leg(&trip);

        let router = build_timetable_router();
        assert_eq!(router.bundle_version(), TIMETABLE_VERSION);
        assert_eq!(router.validity_start(), FIRST_DAY);
        assert_eq!(router.validity_days(), TIMETABLE_DAYS);
        assert_eq!(
            trip.itinerary.place(arrival_place_id).unwrap().name,
            "Kraków"
        );
        assert_eq!(plan.chosen_journey.first_ride.train_label.category, "IC");
    }

    /// The fare data has passes, so that a trip can be priced with one.
    #[test]
    fn the_fare_data_has_passes() {
        assert!(!load_fare_data().passes.passes.is_empty());
    }
}
