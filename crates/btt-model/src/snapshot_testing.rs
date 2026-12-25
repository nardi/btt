//! A small snapshot of a trip from Amsterdam to Pompei Scavi, which the tests of several
//! modules share.
//!
//! The snapshot has a day leg with three journeys, a night leg with one journey and a leg
//! without a journey. The functions for a station, a way and a ride construct the parts of a
//! leg plan.

use std::num::NonZeroU8;

use chrono::NaiveDate;
use smallvec::{SmallVec, smallvec};

use crate::coordinates::GeoCoordinates;
use crate::itinerary::{Itinerary, ItineraryRoute, LegTravelMode, PlaceStay, ViaPlace};
use crate::itinerary_testing::{overnight, place};
use crate::money::{EuroCents, EuroRange};
use crate::plan::{
    AlternativeKind, ArrivalFootpath, Journey, JourneyCostParts, LegPlan, LegPlanStation,
    LegPlanStationIndex, LegPlanningResult, NoJourneyReason, StationWay, TrainLabel, TrainRide,
    TransferAndRide, WayToStationMode,
};
use crate::snapshot::{SnapshotLeg, TripSnapshot};
use crate::time::{DurationMinutes, UnixTimeMinutes};
use crate::trip::Trip;

/// Midnight in UTC of 14 October 2026, the start date of `small_snapshot`, in minutes since
/// the Unix epoch.
const TRIP_START_MINUTES: u32 = 20_740 * 1440;

/// Returns a station of a leg plan.
pub(crate) fn station(
    name: &str,
    latitude: f64,
    longitude: f64,
    time_zone: &str,
) -> LegPlanStation {
    LegPlanStation {
        name: name.into(),
        coordinates: GeoCoordinates::from_degrees(latitude, longitude).unwrap(),
        time_zone: time_zone.into(),
    }
}

/// Returns a way to or from a station.
pub(crate) fn way(minutes: u16, distance_meters: u32, mode: WayToStationMode) -> StationWay {
    StationWay {
        duration: DurationMinutes(minutes),
        distance_meters,
        mode,
    }
}

/// Returns a ride from one station to another, with its times in minutes after
/// `TRIP_START_MINUTES`.
pub(crate) fn ride(stations: [u8; 2], times: [u32; 2], train: [&str; 3]) -> TrainRide {
    let [category, number, operator] = train;
    TrainRide {
        boarding_station: LegPlanStationIndex(stations[0]),
        departure_time: UnixTimeMinutes(TRIP_START_MINUTES + times[0]),
        alighting_station: LegPlanStationIndex(stations[1]),
        arrival_time: UnixTimeMinutes(TRIP_START_MINUTES + times[1]),
        train_label: TrainLabel {
            category: category.into(),
            number: number.into(),
            operator: operator.into(),
            agency: "".into(),
        },
        offers_berths: category == "NJ",
        intermediate_station_coordinates: SmallVec::new(),
        path_coordinates: Vec::new(),
        layout_links: Vec::new(),
    }
}

/// Returns cost parts with only the time door to door and the price, which are the parts
/// that a snapshot keeps.
fn cost_parts(door_to_door_minutes: u32, price: Option<[u32; 3]>) -> JourneyCostParts {
    JourneyCostParts {
        door_to_door_minutes,
        way_to_station_minutes: 0,
        way_to_station_extra_cost: 0,
        transfer_count: 0,
        transfer_cost_each: 0,
        minutes_outside_arrival_window: 0,
        arrival_window_cost: 0,
        sleeping_minutes: 0,
        night_minutes_awake: 0,
        night_awake_cost: 0,
        price: price.map(|[low, median, high]| {
            EuroRange::new(EuroCents(low), EuroCents(median), EuroCents(high)).unwrap()
        }),
        price_cost: 0,
        rest_of_chain_cost: 0,
        total_cost: 0,
    }
}

/// Returns a leg plan without the parts that a snapshot leaves out.
fn leg_plan(
    chosen_journey: Journey,
    alternative_journeys: SmallVec<[Journey; 4]>,
    station_table: SmallVec<[LegPlanStation; 8]>,
) -> LegPlanningResult {
    LegPlanningResult::Found(Box::new(LegPlan {
        chosen_journey,
        follows_traveller_choice: !alternative_journeys.is_empty(),
        alternative_journeys,
        station_table,
        best_journey_cost: 0,
        pass_options: SmallVec::new(),
        departure_window: None,
    }))
}

/// Returns a day leg from Amsterdam to Vienna. Its journeys have a transfer that fills the
/// gap between two rides, a transfer that does not, a footpath and both kinds of alternative.
pub(crate) fn day_leg() -> LegPlanningResult {
    let intercity_express = ["ICE", "125", "db-fernverkehr"];
    let railjet = ["RJX", "63", "oebb"];
    let chosen = Journey {
        access: way(4, 300, WayToStationMode::Walk),
        first_ride: ride([0, 1], [362, 581], intercity_express),
        later_rides: smallvec![TransferAndRide {
            transfer_duration: DurationMinutes(19),
            ride: ride([1, 2], [600, 936], railjet),
        }],
        arrival_footpath: None,
        egress: way(9, 2100, WayToStationMode::LocalTransport),
        sleeping_ride: None,
        // The times of the rides and the ways give the same number of minutes.
        cost_parts: Some(cost_parts(587, Some([9900, 12900, 15900]))),
        alternative_kind: None,
    };
    let cheaper = Journey {
        later_rides: smallvec![TransferAndRide {
            transfer_duration: DurationMinutes(31),
            ride: ride([1, 3], [640, 965], ["Sonderzug", "D 7", "museum-railway"]),
        }],
        arrival_footpath: Some(ArrivalFootpath {
            to_station: LegPlanStationIndex(2),
            way: way(7, 1600, WayToStationMode::LocalTransport),
        }),
        // The times of the rides and the ways give another number of minutes.
        cost_parts: Some(cost_parts(675, Some([4900, 6900, 9900]))),
        alternative_kind: Some(AlternativeKind::Cheaper),
        ..chosen.clone()
    };
    let faster = Journey {
        first_ride: ride([0, 2], [422, 910], intercity_express),
        later_rides: SmallVec::new(),
        cost_parts: Some(cost_parts(500, None)),
        alternative_kind: Some(AlternativeKind::Faster),
        ..chosen.clone()
    };
    let stations = smallvec![
        // A station near its entry in the dictionary, one at the position of its entry and
        // one that the dictionary does not have.
        station("Amsterdam-Centraal", 52.3789, 4.9003, "Europe/Amsterdam"),
        station(
            "Frankfurt (Main) Hbf",
            50.107_676,
            8.664_515,
            "Europe/Berlin"
        ),
        station("Wien Hbf", 48.185_149, 16.377_555, "Europe/Vienna"),
        station("Wien Süßenbrunn Halt", 48.2742, 16.4519, "Europe/Vienna"),
    ];
    leg_plan(chosen, smallvec![cheaper, faster], stations)
}

/// Returns a night leg from Vienna to Rome with one journey, on a train with berths.
fn night_leg() -> LegPlanningResult {
    let night_train = Journey {
        access: way(9, 2100, WayToStationMode::LocalTransport),
        first_ride: ride([0, 1], [4060, 4795], ["NJ", "295", "oebb"]),
        later_rides: SmallVec::new(),
        arrival_footpath: None,
        egress: way(3, 200, WayToStationMode::Walk),
        sleeping_ride: Some(0),
        cost_parts: None,
        alternative_kind: None,
    };
    let stations = smallvec![
        station("Wien Hbf", 48.185_149, 16.377_555, "Europe/Vienna"),
        station("Roma Termini", 41.900_569, 12.502_02, "Europe/Rome"),
    ];
    leg_plan(night_train, SmallVec::new(), stations)
}

/// Returns a snapshot of a trip with a day leg, a night leg and a leg without a journey. The
/// places have both kinds of stay, and the last place is not in the dictionary of cities.
pub(crate) fn small_snapshot() -> TripSnapshot {
    let start_date = NaiveDate::from_ymd_opt(2026, 10, 14).unwrap();
    let mut trip = Trip::new("Vienna and Rome".into(), start_date);
    trip.itinerary = Itinerary::Route(ItineraryRoute {
        origin: place(1, "Amsterdam", 52.3789, 4.9003),
        via_places: vec![
            ViaPlace {
                arriving_leg_travel_mode: LegTravelMode::Daytime,
                place: place(2, "Vienna", 48.2084, 16.3725),
                stay: PlaceStay::Nights(NonZeroU8::new(2).unwrap()),
            },
            ViaPlace {
                arriving_leg_travel_mode: overnight(),
                place: place(3, "Rome", 41.8933, 12.4829),
                stay: PlaceStay::SameDay {
                    stay_range_override: None,
                    prefers_longer_stay: false,
                },
            },
        ],
        final_leg_travel_mode: LegTravelMode::Daytime,
        destination: place(4, "Pompei Scavi", 40.7484, 14.4849),
    });
    let results = [
        day_leg(),
        night_leg(),
        LegPlanningResult::NoJourneyFound(NoJourneyReason::NoConnectionInWindow),
    ];
    let legs: Vec<SnapshotLeg> = trip
        .itinerary
        .legs()
        .zip(results)
        .map(|(leg, result)| SnapshotLeg {
            arrival_place_id: leg.arrival_place.id,
            result,
        })
        .collect();
    TripSnapshot::new(&trip, &legs, start_date, 2_026_101_101)
}

#[cfg(test)]
mod tests {
    //! The tests construct the parts of a leg plan, then check the legs of the snapshot.

    use crate::plan::{LegPlanStationIndex, LegPlanningResult, WayToStationMode};
    use crate::snapshot_testing::{day_leg, ride, small_snapshot, station, way};
    use crate::time::UnixTimeMinutes;

    /// A ride boards and leaves at the given stations of the table.
    ///
    /// The times of a ride count from the start of the trip of the snapshot.
    #[test]
    fn a_ride_connects_two_stations_of_the_table() {
        let night_jet = ride([0, 1], [60, 120], ["NJ", "295", "oebb"]);
        assert_eq!(night_jet.boarding_station, LegPlanStationIndex(0));
        assert_eq!(night_jet.alighting_station, LegPlanStationIndex(1));
        assert_eq!(
            night_jet.arrival_time,
            UnixTimeMinutes(night_jet.departure_time.0 + 60)
        );
        // A night train has berths.
        assert!(night_jet.offers_berths);
    }

    /// A station and a way contain the values that they are constructed from.
    #[test]
    fn a_station_and_a_way_hold_their_values() {
        let station = station("Wien Hbf", 48.185_149, 16.377_555, "Europe/Vienna");
        let way = way(9, 2100, WayToStationMode::LocalTransport);
        assert_eq!(station.name, "Wien Hbf");
        assert_eq!(way.duration.minutes(), 9);
        assert_eq!(way.distance_meters, 2100);
    }

    /// The day leg has a chosen journey and two alternatives over one table of stations.
    #[test]
    fn the_day_leg_has_two_alternative_journeys() {
        let LegPlanningResult::Found(plan) = day_leg() else {
            panic!("The day leg has a plan.");
        };
        assert_eq!(plan.alternative_journeys.len(), 2);
        assert_eq!(plan.station_table.len(), 4);
    }

    /// The snapshot contains a result for each leg of its trip.
    #[test]
    fn the_snapshot_has_a_result_for_each_leg() {
        let snapshot = small_snapshot();
        assert_eq!(snapshot.legs.len(), snapshot.trip.itinerary.legs().count());
    }
}
