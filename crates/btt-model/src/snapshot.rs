//! A trip with its planned journeys, as the traveller shares it with the web viewer.
//!
//! The module decides which parts of a trip the viewer receives, and defines the document of a
//! trip file that the app can open again as a trip to edit. The format of the link that contains
//! a snapshot is in [`link`](crate::link).

use std::num::NonZeroU32;

use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;
use smol_str::SmolStr;
use specta::Type;
use uuid::Uuid;

use crate::coordinates::{GeoCoordinates, Latitude, Longitude};
use crate::edit::{MAXIMUM_PLACE_COUNT, drop_choices_of_missing_legs};
use crate::itinerary::{
    Itinerary, ItineraryRoute, LegTravelMode, OvernightLegOptions, PlaceStay, StationSearchRadius,
    TripPlace, TripPlaceId, ViaPlace,
};
use crate::link::names_a_city;
use crate::plan::{
    Journey, JourneyChoice, JourneyCostParts, LegPlan, LegPlanStation, LegPlanStationIndex,
    LegPlanningResult, TrainLabel, TrainRide, TransferAndRide,
};
use crate::trip::{ChosenJourney, Trip, TripId, TripPreferences};

/// Everything the web viewer shows of a trip, already computed.
///
/// The viewer needs no timetable, no prices and no planner, so the snapshot holds the chosen and
/// alternative journeys of every leg with their prices. It leaves out what only the desktop app
/// uses: traveller profiles, the settings of the trip and its places, the cost parts of a journey,
/// the geometry of the trains and the options for pass days. `TripSnapshot::new` removes those, so a snapshot decoded from a link
/// equals the snapshot that was encoded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct TripSnapshot {
    /// The trip, with the places, the stays and the time windows.
    pub trip: Trip,
    /// The planned legs in itinerary order. A leg that was not planned when the traveller
    /// shared the trip has no entry.
    pub legs: Vec<SnapshotLeg>,
    /// The day the legs were planned and priced, which the viewer shows at the top.
    pub planned_at: NaiveDate,
    /// Version of the timetable bundle the plans come from. Zero for plans from the stub
    /// backend.
    pub bundle_version: u32,
}

impl TripSnapshot {
    /// Builds a snapshot of a trip and the results the traveller sees for its legs.
    ///
    /// Drops what the viewer does not show, and legs that the itinerary does not have. The
    /// legs end up in itinerary order.
    pub fn new(
        trip: &Trip,
        legs: &[SnapshotLeg],
        planned_at: NaiveDate,
        bundle_version: u32,
    ) -> Self {
        let mut ordered_legs: Vec<SnapshotLeg> = Vec::new();
        for itinerary_leg in trip.itinerary.legs() {
            let arrival_place_id = itinerary_leg.arrival_place.id;
            if let Some(leg) = legs
                .iter()
                .find(|leg| leg.arrival_place_id == arrival_place_id)
            {
                ordered_legs.push(SnapshotLeg {
                    arrival_place_id,
                    result: shared_result(&leg.result),
                });
            }
        }
        Self {
            trip: shared_trip(trip),
            legs: ordered_legs,
            planned_at,
            bundle_version,
        }
    }

    /// Returns the snapshot with only the chosen journey of every leg. The link is a lot
    /// smaller, which a QR code needs.
    #[must_use]
    pub fn chosen_journeys_only(mut self) -> Self {
        for leg in &mut self.legs {
            if let LegPlanningResult::Found(plan) = &mut leg.result {
                plan.alternative_journeys.clear();
                drop_unused_stations(plan);
            }
        }
        self
    }

    /// Returns the snapshot without the price of any journey, which makes the link a little
    /// smaller. The viewer shows no price where there is none.
    #[must_use]
    pub fn without_prices(mut self) -> Self {
        for leg in &mut self.legs {
            if let LegPlanningResult::Found(plan) = &mut leg.result {
                let journeys =
                    std::iter::once(&mut plan.chosen_journey).chain(&mut plan.alternative_journeys);
                for journey in journeys {
                    if let Some(parts) = &mut journey.cost_parts {
                        parts.price = None;
                        parts.price_cost = 0;
                    }
                }
            }
        }
        self
    }

    /// Returns the snapshot with the name of a place left empty where the viewer can name the
    /// place by its nearest station, which makes the link smaller. A place whose name is a city
    /// of the dictionary keeps it, because a link writes such a name in a few bits. Nothing
    /// changes when no leg has stations to name a place by.
    #[must_use]
    pub fn without_place_names(mut self) -> Self {
        let has_stations = self.legs.iter().any(|leg| {
            matches!(&leg.result, LegPlanningResult::Found(plan) if !plan.station_table.is_empty())
        });
        if !has_stations {
            return self;
        }
        let blank = |place: &mut TripPlace| {
            if !names_a_city(place) {
                place.name = SmolStr::default();
            }
        };
        match &mut self.trip.itinerary {
            Itinerary::Empty => {}
            Itinerary::OriginOnly(origin) => blank(origin),
            Itinerary::Route(route) => {
                blank(&mut route.origin);
                for via_place in &mut route.via_places {
                    blank(&mut via_place.place);
                }
                blank(&mut route.destination);
            }
        }
        self
    }
}

/// The result for one leg of a snapshot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct SnapshotLeg {
    /// Place at which the leg arrives, which identifies the leg in the itinerary.
    pub arrival_place_id: TripPlaceId,
    /// The journeys of the leg, or why there are none.
    pub result: LegPlanningResult,
}

/// A snapshot as it is exported, with the schema version of its document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub struct StoredSnapshot {
    /// Version of the document layout, which the reader checks before it reads the rest.
    pub schema_version: u16,
    /// The snapshot itself.
    pub snapshot: TripSnapshot,
    /// The trip with its settings and the journeys the traveller picked, so that the app can
    /// open the file as a trip to edit. It has no ID and no travellers. The viewer ignores it.
    /// Files from older versions do not have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub editable_trip: Option<Trip>,
}

impl StoredSnapshot {
    /// Builds the document of a `.btt` file from a snapshot and the trip it was made from.
    ///
    /// The document holds the trip a second time as `editable_trip`, without its ID and without
    /// its travellers. Traveller profiles are not in the file, so their IDs have no use for the
    /// reader.
    pub fn of_trip(snapshot: TripSnapshot, trip: &Trip) -> Self {
        let mut editable_trip = trip.clone();
        editable_trip.id = TripId(Uuid::nil());
        editable_trip.preferences.traveller_ids.clear();
        Self {
            schema_version: SNAPSHOT_SCHEMA_VERSION,
            snapshot,
            editable_trip: Some(editable_trip),
        }
    }

    /// Returns the trip of the document as a new trip to edit, with a new ID.
    ///
    /// A document without `editable_trip` gives the trip of the snapshot, with default settings.
    /// The chosen journey of each planned leg then becomes a picked journey, so that the planner
    /// keeps the journeys of the file where the timetable still has them.
    ///
    /// # Errors
    ///
    /// Returns an error when a newer version of the app wrote the document, or when the trip
    /// has too many places or two places with the same ID.
    pub fn into_editable_trip(self) -> Result<Trip, TripFileError> {
        if self.schema_version > SNAPSHOT_SCHEMA_VERSION {
            return Err(TripFileError::NewerSchema(self.schema_version));
        }
        let mut trip = match self.editable_trip {
            Some(trip) => trip,
            None => trip_with_snapshot_choices(self.snapshot),
        };
        let place_ids: Vec<u32> = trip
            .itinerary
            .trip_places()
            .map(|place| place.id.0.get())
            .collect();
        if place_ids.len() > MAXIMUM_PLACE_COUNT {
            return Err(TripFileError::InvalidTrip("it has too many places"));
        }
        let mut sorted_ids = place_ids.clone();
        sorted_ids.sort_unstable();
        sorted_ids.dedup();
        if sorted_ids.len() != place_ids.len() {
            return Err(TripFileError::InvalidTrip("two places have the same ID"));
        }
        trip.id = TripId::new_v7();
        trip.preferences.traveller_ids.clear();
        // A new place must not reuse the ID of a place in the file.
        trip.next_place_id = trip.next_place_id.max(next_place_id_after(&trip.itinerary));
        drop_choices_of_missing_legs(&mut trip);
        Ok(trip)
    }
}

/// Why a trip file cannot be opened as a trip.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TripFileError {
    /// A newer version of the app wrote the file.
    #[error("a newer version of the app wrote this file (schema version {0})")]
    NewerSchema(u16),
    /// The trip in the file breaks a rule that every trip follows.
    #[error("the trip in this file is not valid: {0}")]
    InvalidTrip(&'static str),
}

/// Schema version that `StoredSnapshot` documents written by this build carry.
///
/// A change that old viewers cannot read bumps it. The viewer reads every older version, so a
/// link that was sent once keeps opening.
pub const SNAPSHOT_SCHEMA_VERSION: u16 = 2;

/// Returns the place ID that follows the highest ID of the itinerary, which is how a reader
/// restores the counter of a snapshot that does not hold it.
pub(crate) fn next_place_id_after(itinerary: &Itinerary) -> NonZeroU32 {
    let highest = itinerary
        .trip_places()
        .map(|place| place.id.0.get())
        .max()
        .unwrap_or(0);
    NonZeroU32::new(highest.saturating_add(1)).unwrap_or(NonZeroU32::MIN)
}

/// Size of the steps that a snapshot places its places in, in microdegrees, which is about 11
/// meters. A place is a point that the traveller picked on a map or found by search, and a
/// difference of a few meters changes neither the map nor the stations around it, but it saves
/// a byte in every link.
pub(crate) const PLACE_STEP_MICRODEGREES: i64 = 100;

/// Returns the trip of a snapshot with the chosen journey of each planned leg as a picked
/// journey.
fn trip_with_snapshot_choices(snapshot: TripSnapshot) -> Trip {
    let mut trip = snapshot.trip;
    let choices: Vec<ChosenJourney> = trip
        .itinerary
        .legs()
        .filter_map(|leg| {
            let snapshot_leg = snapshot
                .legs
                .iter()
                .find(|snapshot_leg| snapshot_leg.arrival_place_id == leg.arrival_place.id)?;
            let LegPlanningResult::Found(plan) = &snapshot_leg.result else {
                return None;
            };
            Some(ChosenJourney {
                departure_place_id: leg.departure_place.id,
                arrival_place_id: leg.arrival_place.id,
                choice: JourneyChoice::of_journey(&plan.chosen_journey),
            })
        })
        .collect();
    trip.chosen_journeys = choices;
    trip
}

/// Returns the trip as the snapshot keeps it: without an ID, without traveller profiles, without
/// the journeys the traveller picked and without the settings that only steer the planner. Those
/// settings have their default values, because the viewer shows the planned journeys and has no
/// use for the settings that led to them. The stays and the times of the overnight legs stay,
/// since the dates and the notes of the itinerary follow from them.
fn shared_trip(trip: &Trip) -> Trip {
    let itinerary = shared_itinerary(&trip.itinerary);
    Trip {
        id: TripId(Uuid::nil()),
        name: trip.name.clone(),
        start_date: trip.start_date,
        next_place_id: next_place_id_after(&itinerary),
        itinerary,
        preferences: TripPreferences::default(),
        chosen_journeys: Vec::new(),
        leg_transfer_overrides: Vec::new(),
    }
}

/// Returns the itinerary with every place at the nearest multiple of `PLACE_STEP_MICRODEGREES`
/// and without the settings that a snapshot leaves out.
fn shared_itinerary(itinerary: &Itinerary) -> Itinerary {
    let shared_place = |place: &TripPlace| {
        let snap = |microdegrees: i32| {
            let steps = (i64::from(microdegrees) + PLACE_STEP_MICRODEGREES / 2)
                .div_euclid(PLACE_STEP_MICRODEGREES);
            // The limits of both axes are multiples of the step, so the result stays in range.
            i32::try_from(steps * PLACE_STEP_MICRODEGREES).unwrap_or(microdegrees)
        };
        let coordinates = GeoCoordinates {
            latitude: Latitude::from_microdegrees(snap(place.coordinates.latitude.microdegrees()))
                .unwrap_or(place.coordinates.latitude),
            longitude: Longitude::from_microdegrees(snap(
                place.coordinates.longitude.microdegrees(),
            ))
            .unwrap_or(place.coordinates.longitude),
        };
        TripPlace {
            coordinates,
            station_search_radius: StationSearchRadius::DEFAULT,
            window_override: None,
            ..place.clone()
        }
    };
    let shared_travel_mode = |travel_mode: LegTravelMode| match travel_mode {
        LegTravelMode::Daytime => LegTravelMode::Daytime,
        LegTravelMode::Overnight(options) => LegTravelMode::Overnight(OvernightLegOptions {
            accepted_berths: OvernightLegOptions::DEFAULT.accepted_berths,
            ..options
        }),
    };
    let shared_stay = |stay: PlaceStay| match stay {
        PlaceStay::Nights(nights) => PlaceStay::Nights(nights),
        PlaceStay::SameDay { .. } => PlaceStay::SameDay {
            stay_range_override: None,
            prefers_longer_stay: false,
        },
    };
    match itinerary {
        Itinerary::Empty => Itinerary::Empty,
        Itinerary::OriginOnly(origin) => Itinerary::OriginOnly(shared_place(origin)),
        Itinerary::Route(route) => Itinerary::Route(ItineraryRoute {
            origin: shared_place(&route.origin),
            via_places: route
                .via_places
                .iter()
                .map(|via_place| ViaPlace {
                    arriving_leg_travel_mode: shared_travel_mode(
                        via_place.arriving_leg_travel_mode,
                    ),
                    place: shared_place(&via_place.place),
                    stay: shared_stay(via_place.stay),
                })
                .collect(),
            final_leg_travel_mode: shared_travel_mode(route.final_leg_travel_mode),
            destination: shared_place(&route.destination),
        }),
    }
}

/// Returns a leg result as the snapshot keeps it.
fn shared_result(result: &LegPlanningResult) -> LegPlanningResult {
    match result {
        LegPlanningResult::Found(plan) => {
            let mut shared = LegPlan {
                chosen_journey: shared_journey(&plan.chosen_journey),
                alternative_journeys: plan
                    .alternative_journeys
                    .iter()
                    .map(shared_journey)
                    .collect(),
                station_table: plan.station_table.clone(),
                follows_traveller_choice: plan.follows_traveller_choice,
                best_journey_cost: 0,
                pass_options: SmallVec::new(),
                departure_window: None,
            };
            drop_unused_stations(&mut shared);
            LegPlanningResult::Found(Box::new(shared))
        }
        LegPlanningResult::NoJourneyFound(reason) => LegPlanningResult::NoJourneyFound(*reason),
    }
}

/// Removes the stations that no journey of the plan uses, and the repeats of a station, which
/// the planner's table holds for every station it considered near the places. The journeys
/// point at the new table.
fn drop_unused_stations(plan: &mut LegPlan) {
    let mut used = vec![false; plan.station_table.len()];
    let journeys = std::iter::once(&plan.chosen_journey).chain(&plan.alternative_journeys);
    for journey in journeys {
        let footpath_station = journey.arrival_footpath.map(|footpath| footpath.to_station);
        let ride_stations = journey
            .rides()
            .flat_map(|ride| [ride.boarding_station, ride.alighting_station]);
        for station in ride_stations.chain(footpath_station) {
            if let Some(flag) = used.get_mut(usize::from(station.0)) {
                *flag = true;
            }
        }
    }
    let mut kept: SmallVec<[LegPlanStation; 8]> = SmallVec::new();
    let mut mapping = Vec::with_capacity(plan.station_table.len());
    for (index, station) in plan.station_table.iter().enumerate() {
        let position = match kept.iter().position(|candidate| candidate == station) {
            Some(position) => position,
            None if used[index] => {
                kept.push(station.clone());
                kept.len() - 1
            }
            None => 0,
        };
        // The table holds at most 256 stations, which the index of a station can name.
        mapping.push(LegPlanStationIndex(u8::try_from(position).unwrap_or(0)));
    }
    for journey in std::iter::once(&mut plan.chosen_journey).chain(&mut plan.alternative_journeys) {
        journey.remap_stations(&mapping);
    }
    plan.station_table = kept;
}

/// Returns a journey as the snapshot keeps it: without the geometry of its trains, without their
/// layout links, without the agency of its trains and with only the door-to-door time and the price of its cost parts.
fn shared_journey(journey: &Journey) -> Journey {
    let shared_ride = |ride: &TrainRide| TrainRide {
        intermediate_station_coordinates: SmallVec::new(),
        path_coordinates: Vec::new(),
        layout_links: Vec::new(),
        train_label: TrainLabel {
            agency: SmolStr::default(),
            ..ride.train_label.clone()
        },
        ..ride.clone()
    };
    Journey {
        access: journey.access,
        first_ride: shared_ride(&journey.first_ride),
        later_rides: journey
            .later_rides
            .iter()
            .map(|later| TransferAndRide {
                transfer_duration: later.transfer_duration,
                ride: shared_ride(&later.ride),
            })
            .collect(),
        arrival_footpath: journey.arrival_footpath,
        egress: journey.egress,
        sleeping_ride: journey.sleeping_ride,
        cost_parts: journey.cost_parts.map(|parts| JourneyCostParts {
            door_to_door_minutes: parts.door_to_door_minutes,
            way_to_station_minutes: 0,
            way_to_station_extra_cost: 0,
            transfer_count: 0,
            transfer_cost_each: 0,
            minutes_outside_arrival_window: 0,
            arrival_window_cost: 0,
            sleeping_minutes: 0,
            night_minutes_awake: 0,
            night_awake_cost: 0,
            price: parts.price,
            price_cost: 0,
            rest_of_chain_cost: 0,
            total_cost: 0,
        }),
        alternative_kind: journey.alternative_kind,
    }
}

#[cfg(test)]
mod tests {
    //! The tests take a snapshot of a trip with settings, reduce it and then open it again from a
    //! trip file.

    use std::num::NonZeroU32;

    use uuid::Uuid;

    use crate::itinerary::TripPlaceId;
    use crate::snapshot::{PLACE_STEP_MICRODEGREES, SnapshotLeg, TripSnapshot};
    use crate::snapshot_testing::small_snapshot;
    use crate::trip::{PriceWeight, TravellerId, Trip, TripId, TripPreferences};

    /// Returns the trip of the small snapshot with a traveller and a price weight of its own.
    fn trip_with_settings() -> Trip {
        let mut trip = small_snapshot().trip;
        trip.id = TripId::new_v7();
        trip.preferences.traveller_ids.push(TravellerId::new_v7());
        trip.preferences.price_weight = PriceWeight::FRUGAL;
        trip
    }

    /// Returns a snapshot of the trip with the legs of the small snapshot.
    fn snapshot_of(trip: &Trip, legs: &[SnapshotLeg]) -> TripSnapshot {
        let snapshot = small_snapshot();
        TripSnapshot::new(trip, legs, snapshot.planned_at, snapshot.bundle_version)
    }

    /// A snapshot holds the legs in itinerary order and drops legs that the trip does not have.
    #[test]
    fn a_snapshot_holds_the_legs_of_the_itinerary_in_order() {
        let mut legs = small_snapshot().legs;
        legs.reverse();
        let mut stale = legs[0].clone();
        stale.arrival_place_id = TripPlaceId(NonZeroU32::MAX);
        legs.push(stale);
        let snapshot = snapshot_of(&trip_with_settings(), &legs);
        assert_eq!(snapshot.legs, small_snapshot().legs);
    }

    /// A snapshot has no ID, travellers or settings of the trip.
    ///
    /// A shared link then says nothing about the person who planned the trip.
    #[test]
    fn a_snapshot_keeps_nothing_about_the_traveller() {
        let snapshot = snapshot_of(&trip_with_settings(), &small_snapshot().legs);
        assert_eq!(snapshot.trip.id, TripId(Uuid::nil()));
        assert_eq!(snapshot.trip.preferences, TripPreferences::default());
        assert!(snapshot.trip.chosen_journeys.is_empty());
    }

    /// A snapshot places each place on a grid of steps of about 11 meters.
    #[test]
    fn a_snapshot_places_each_place_on_a_grid() {
        let trip = trip_with_settings();
        let snapshot = snapshot_of(&trip, &small_snapshot().legs);
        let step = i32::try_from(PLACE_STEP_MICRODEGREES).unwrap();
        for (shared, original) in snapshot
            .trip
            .itinerary
            .trip_places()
            .zip(trip.itinerary.trip_places())
        {
            let latitude = shared.coordinates.latitude.microdegrees();
            assert_eq!(latitude % step, 0);
            assert!((latitude - original.coordinates.latitude.microdegrees()).abs() <= step / 2);
        }
    }

    /// The snapshot can drop more parts of the trip, so that its link is shorter.
    mod smaller_links {
        use crate::plan::LegPlanningResult;
        use crate::snapshot_testing::small_snapshot;

        /// Without alternatives, a leg keeps only the stations that its chosen journey uses.
        #[test]
        fn chosen_journeys_only_drops_the_alternatives() {
            let smaller = small_snapshot().chosen_journeys_only();
            let LegPlanningResult::Found(plan) = &smaller.legs[0].result else {
                panic!("The day leg has a plan.");
            };
            assert!(plan.alternative_journeys.is_empty());
            assert_eq!(plan.station_table.len(), 3);
        }

        /// Without prices, no journey has a price.
        #[test]
        fn without_prices_drops_each_price() {
            let smaller = small_snapshot().without_prices();
            let LegPlanningResult::Found(plan) = &smaller.legs[0].result else {
                panic!("The day leg has a plan.");
            };
            assert_eq!(plan.chosen_journey.cost_parts.unwrap().price, None);
        }

        /// A place keeps its name when it names a city, because the link writes it in few bits.
        #[test]
        fn without_place_names_keeps_the_names_of_cities() {
            let smaller = small_snapshot().without_place_names();
            let names: Vec<_> = smaller
                .trip
                .itinerary
                .trip_places()
                .map(|place| place.name.as_str())
                .collect();
            assert_eq!(names, ["Amsterdam", "Vienna", "Rome", ""]);
        }
    }

    /// A trip file holds a snapshot and can open as a new trip.
    mod trip_files {
        use crate::itinerary::Itinerary;
        use crate::snapshot::tests::trip_with_settings;
        use crate::snapshot::{
            SNAPSHOT_SCHEMA_VERSION, StoredSnapshot, TripFileError, next_place_id_after,
        };
        use crate::snapshot_testing::small_snapshot;
        use crate::trip::PriceWeight;

        /// The new trip keeps the settings of the original trip under another ID.
        ///
        /// The file holds no travellers, so the new trip has none.
        #[test]
        fn a_trip_file_opens_as_a_new_trip() {
            let original = trip_with_settings();
            let document = StoredSnapshot::of_trip(small_snapshot(), &original);
            assert_eq!(document.schema_version, SNAPSHOT_SCHEMA_VERSION);

            let trip = document.into_editable_trip().unwrap();
            assert_ne!(trip.id, original.id);
            assert_eq!(trip.preferences.price_weight, PriceWeight::FRUGAL);
            assert!(trip.preferences.traveller_ids.is_empty());
        }

        /// A file without an editable trip turns the journeys of the snapshot into choices.
        ///
        /// The planner then keeps the journeys of the file where the timetable still has them.
        #[test]
        fn a_file_without_an_editable_trip_takes_the_journeys_as_choices() {
            let document = StoredSnapshot {
                schema_version: SNAPSHOT_SCHEMA_VERSION,
                snapshot: small_snapshot(),
                editable_trip: None,
            };
            let trip = document.into_editable_trip().unwrap();
            // The third leg has no journey, so it has no choice.
            assert_eq!(trip.chosen_journeys.len(), 2);
        }

        /// The next ID follows the highest ID of the places.
        #[test]
        fn the_next_place_id_follows_the_highest_id() {
            let trip = small_snapshot().trip;
            assert_eq!(next_place_id_after(&trip.itinerary).get(), 5);
        }

        /// A file of a newer version of the app is refused.
        #[test]
        fn a_file_of_a_newer_version_is_refused() {
            let document = StoredSnapshot {
                schema_version: SNAPSHOT_SCHEMA_VERSION + 1,
                snapshot: small_snapshot(),
                editable_trip: None,
            };
            assert_eq!(
                document.into_editable_trip(),
                Err(TripFileError::NewerSchema(SNAPSHOT_SCHEMA_VERSION + 1))
            );
        }

        /// A file with two places of one ID is refused.
        #[test]
        fn a_file_with_two_places_of_one_id_is_refused() {
            let mut trip = small_snapshot().trip;
            if let Itinerary::Route(route) = &mut trip.itinerary {
                route.destination.id = route.origin.id;
            }
            let document = StoredSnapshot::of_trip(small_snapshot(), &trip);
            assert_eq!(
                document.into_editable_trip(),
                Err(TripFileError::InvalidTrip("two places have the same ID"))
            );
        }
    }
}
