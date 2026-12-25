//! What each leg of a trip needs for planning, and the cache keys of the legs.
//!
//! A leg planning input contains only what changes the result of planning its leg. The cache
//! can therefore keep a result while the input stays the same. Legs that are joined by same-day
//! stops form a chain, which the planner plans together.

use btt_model::{
    DailyTimeWindow, DurationMinutes, GeoCoordinates, InterrailPassPolicy, JourneyChoice,
    LegTravelMode, PlaceStay, PlaceWindowOverride, PriceWeight, SameDayStayRange,
    StationSearchRadius, TransferAversion, Trip, TripPlace, TripPlaceId,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

/// Everything that affects the result of planning one leg, and nothing else.
///
/// Two legs with equal inputs get the same result, which is what the cache relies on. Names of
/// places are left out for that reason.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LegPlanningInput {
    /// Where and when the leg starts.
    pub departure: LegEndpoint,
    /// Where and when the leg ends.
    pub arrival: LegEndpoint,
    /// Local date on which the leg departs.
    pub departure_date: NaiveDate,
    /// Whether the leg includes a night train.
    pub travel_mode: LegTravelMode,
    /// Shortest time allowed between two trains.
    pub minimum_transfer_time: DurationMinutes,
    /// How the planner treats trains the pass does not cover.
    pub pass_policy: InterrailPassPolicy,
    /// Trade-off between travel time and transfers when picking a journey.
    pub transfer_aversion: TransferAversion,
    /// How many minutes of travel time one euro of the journey's price is worth, in hundredths
    /// of a minute. Zero plans by time alone, and a plan at any weight ranks the journeys by
    /// their cost and their price together.
    pub price_weight: PriceWeight,
    /// The journey the traveller picked for this leg, which the planner shows when it can.
    pub chosen_journey: Option<JourneyChoice>,
}

impl LegPlanningInput {
    /// Returns the cache key of this input for a backend.
    ///
    /// The key hashes the `postcard` encoding with `xxh3`, which gives the same value on every
    /// run and every machine, so it can go into persistent storage. `backend_namespace` separates
    /// results of different backends and timetable bundle versions.
    pub fn cache_key(&self, backend_namespace: u64) -> LegCacheKey {
        // Every field is a plain value that postcard encodes without failing.
        LegCacheKey(xxhash_rust::xxh3::xxh3_64_with_seed(
            &self.key_bytes(),
            backend_namespace,
        ))
    }

    /// Returns the encoding of this input that the cache key hashes. It lists the fields one by
    /// one, and the price weight only when it is above zero, so results planned without prices
    /// keep the keys they always had.
    fn key_bytes(&self) -> Vec<u8> {
        let parts = (
            &self.departure,
            &self.arrival,
            &self.departure_date,
            &self.travel_mode,
            &self.minimum_transfer_time,
            &self.pass_policy,
            &self.transfer_aversion,
            &self.chosen_journey,
        );
        if self.price_weight.hundredths_of_minute_per_euro() > 0 {
            postcard::to_stdvec(&(parts, self.price_weight)).unwrap_or_default()
        } else {
            postcard::to_stdvec(&parts).unwrap_or_default()
        }
    }
}

/// Returns the planning input of every leg of a trip, in travel order.
pub fn leg_planning_inputs(trip: &Trip) -> SmallVec<[IdentifiedLegInput; 16]> {
    let preferences = &trip.preferences;
    let departure_dates = trip.itinerary.leg_departure_dates(trip.start_date);
    let windows_of = |place: &TripPlace| place.windows(preferences.default_windows);
    trip.itinerary
        .legs()
        .zip(departure_dates)
        .map(|(leg, departure_date)| IdentifiedLegInput {
            arrival_place_id: leg.arrival_place.id,
            input: LegPlanningInput {
                departure: LegEndpoint {
                    coordinates: leg.departure_place.coordinates,
                    station_search_radius: leg.departure_place.station_search_radius,
                    time_window: windows_of(leg.departure_place).departure,
                },
                arrival: LegEndpoint {
                    coordinates: leg.arrival_place.coordinates,
                    station_search_radius: leg.arrival_place.station_search_radius,
                    time_window: windows_of(leg.arrival_place).arrival,
                },
                departure_date,
                travel_mode: *leg.travel_mode,
                minimum_transfer_time: trip
                    .minimum_transfer_time_of_leg(leg.departure_place.id, leg.arrival_place.id),
                pass_policy: preferences.pass_policy,
                transfer_aversion: preferences.transfer_aversion,
                price_weight: preferences.price_weight,
                chosen_journey: trip
                    .chosen_journeys
                    .iter()
                    .find(|chosen| {
                        chosen.departure_place_id == leg.departure_place.id
                            && chosen.arrival_place_id == leg.arrival_place.id
                    })
                    .map(|chosen| chosen.choice.clone()),
            },
        })
        .collect()
}

/// A leg planning input together with the place that identifies its leg.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IdentifiedLegInput {
    /// Place at which the leg arrives.
    pub arrival_place_id: TripPlaceId,
    /// What the leg needs for planning.
    pub input: LegPlanningInput,
}

/// One end of a leg, with the time window that applies at that end.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct LegEndpoint {
    /// Point the traveller leaves from or travels to.
    pub coordinates: GeoCoordinates,
    /// Largest distance to a station the planner may use.
    pub station_search_radius: StationSearchRadius,
    /// Local-time window for departing from or arriving at this end.
    pub time_window: DailyTimeWindow,
}

/// Groups the legs of a trip into chains joined by same-day stops, in travel order.
pub fn leg_chain_inputs(trip: &Trip) -> SmallVec<[LegChainInput; 8]> {
    let mut chains: SmallVec<[LegChainInput; 8]> = SmallVec::new();
    for (leg, input) in trip.itinerary.legs().zip(leg_planning_inputs(trip)) {
        let same_day_stop = match leg.stay_at_departure_place {
            Some(PlaceStay::SameDay {
                stay_range_override,
                prefers_longer_stay,
            }) => Some(SameDayStop {
                stay_range: stay_range_override.unwrap_or(trip.preferences.default_same_day_stay),
                prefers_longer_stay: *prefers_longer_stay,
                has_departure_window: matches!(
                    leg.departure_place.window_override,
                    Some(PlaceWindowOverride::Departure(_) | PlaceWindowOverride::Both(_))
                ),
            }),
            Some(PlaceStay::Nights(_)) | None => None,
        };
        match (same_day_stop, chains.last_mut()) {
            (Some(stop), Some(chain)) => {
                chain.stops.push(stop);
                chain.legs.push(input);
            }
            _ => chains.push(LegChainInput {
                legs: smallvec::smallvec![input],
                stops: SmallVec::new(),
            }),
        }
    }
    chains
}

/// Legs joined by same-day stops, which the planner plans together, because the arrival of
/// one leg limits when the next can leave. A leg after a place with nights starts a new chain,
/// so most chains hold a single leg.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LegChainInput {
    /// The legs in travel order. Never empty.
    pub legs: SmallVec<[IdentifiedLegInput; 4]>,
    /// The stop between leg `i` and leg `i + 1`.
    pub stops: SmallVec<[SameDayStop; 3]>,
}

impl LegChainInput {
    /// Returns the cache key of one leg of the chain.
    ///
    /// A single leg keeps the key of its own input. A leg of a longer chain depends on every
    /// leg and stop of the chain, so its key covers all of them and the leg's position.
    pub fn leg_cache_key(&self, backend_namespace: u64, leg_index: usize) -> LegCacheKey {
        if self.legs.len() == 1 {
            return self.legs[0].input.cache_key(backend_namespace);
        }
        // The legs are encoded with the length prefix a sequence encoding has, so a chain of
        // legs without a price weight keeps the key it always had.
        let mut encoded = postcard::to_stdvec(&self.legs.len()).unwrap_or_default();
        for leg in &self.legs {
            encoded.extend(leg.input.key_bytes());
        }
        encoded.extend(
            // Every field is a plain value that postcard encodes without failing.
            postcard::to_stdvec(&(&self.stops, leg_index)).unwrap_or_default(),
        );
        LegCacheKey(xxhash_rust::xxh3::xxh3_64_with_seed(
            &encoded,
            backend_namespace,
        ))
    }
}

/// A place with a same-day stay between two legs of a chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SameDayStop {
    /// Shortest and longest stay the traveller wants.
    pub stay_range: SameDayStayRange,
    /// Whether a longer stay within the range is better.
    pub prefers_longer_stay: bool,
    /// Whether the traveller set a departure window for the place, which then bounds the
    /// departure next to the stay range.
    pub has_departure_window: bool,
}

/// Identifies a leg result in the cache. Covers the leg input and the backend that planned it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LegCacheKey(pub u64);

#[cfg(test)]
mod tests {
    //! Demonstrations for the cache keys of the legs of a trip. An edit changes only the keys
    //! of the legs that it affects, so the other legs keep their cached results.

    use btt_model::{
        DurationMinutes, GeoCoordinates, JourneyChoice, PlaceStay, PriceWeight,
        StationSearchRadius, TrainLabel, Trip, TripEdit, UnixTimeMinutes, apply_edit,
    };
    use smallvec::SmallVec;

    use crate::input::{
        IdentifiedLegInput, LegCacheKey, LegEndpoint, LegPlanningInput, leg_planning_inputs,
    };
    use crate::input_testing::{FOUR_CITIES, place_id, trip_with_places};

    /// Returns the cache key of each leg of a trip, in travel order.
    fn cache_keys(trip: &Trip) -> Vec<LegCacheKey> {
        leg_planning_inputs(trip)
            .iter()
            .map(|leg| leg.input.cache_key(1))
            .collect()
    }

    /// A trip gives one planning input for each leg, in travel order.
    #[test]
    fn each_leg_runs_from_one_place_to_the_next() {
        let trip = trip_with_places(&FOUR_CITIES);
        let inputs: SmallVec<[IdentifiedLegInput; 16]> = leg_planning_inputs(&trip);
        assert_eq!(inputs.len(), 3);
        let first: &LegPlanningInput = &inputs[0].input;
        let amsterdam = trip.itinerary.trip_places().next().unwrap();
        assert_eq!(
            first.departure,
            LegEndpoint {
                coordinates: amsterdam.coordinates,
                station_search_radius: StationSearchRadius::DEFAULT,
                time_window: amsterdam
                    .windows(trip.preferences.default_windows)
                    .departure,
            }
        );
        assert_eq!(first.departure_date, trip.start_date);
        assert_eq!(inputs[0].arrival_place_id, place_id(&trip, 1));
    }

    /// Renaming a place keeps every cache key.
    ///
    /// A name does not change the journeys, so the inputs do not contain it.
    #[test]
    fn renaming_a_place_keeps_every_key() {
        let mut trip = trip_with_places(&FOUR_CITIES);
        let before = cache_keys(&trip);
        let edited_place_id = place_id(&trip, 1);
        apply_edit(
            &mut trip,
            TripEdit::RenamePlace {
                place_id: edited_place_id,
                name: "Berlin Hbf".into(),
            },
        )
        .unwrap();
        assert_eq!(cache_keys(&trip), before);
    }

    /// Choosing a journey changes the key of its leg only.
    #[test]
    fn choosing_a_journey_changes_only_its_leg() {
        let mut trip = trip_with_places(&FOUR_CITIES);
        let before = cache_keys(&trip);
        let choice = JourneyChoice {
            first_departure_time: UnixTimeMinutes(29_000_000),
            trains: smallvec::smallvec![TrainLabel {
                category: "ICE".into(),
                number: "145".into(),
                operator: "db-fernverkehr".into(),
                agency: "DB Fernverkehr AG".into(),
            }],
        };
        let arrival_place_id = place_id(&trip, 1);
        apply_edit(
            &mut trip,
            TripEdit::ChooseJourney {
                arrival_place_id,
                choice: Some(Box::new(choice.clone())),
            },
        )
        .unwrap();
        let inputs = leg_planning_inputs(&trip);
        assert_eq!(inputs[0].input.chosen_journey, Some(choice));
        let after = cache_keys(&trip);
        assert_ne!(after[0], before[0]);
        assert_eq!(after[1..], before[1..]);
    }

    /// A minimum transfer time for one leg changes the key of that leg only.
    #[test]
    fn a_transfer_time_override_changes_only_its_leg() {
        let mut trip = trip_with_places(&FOUR_CITIES);
        let before = cache_keys(&trip);
        let arrival_place_id = place_id(&trip, 2);
        apply_edit(
            &mut trip,
            TripEdit::SetLegMinimumTransferTime {
                arrival_place_id,
                minimum_transfer_time: Some(DurationMinutes(30)),
            },
        )
        .unwrap();
        let inputs = leg_planning_inputs(&trip);
        assert_eq!(inputs[1].input.minimum_transfer_time, DurationMinutes(30));
        assert_eq!(
            inputs[0].input.minimum_transfer_time,
            trip.preferences.minimum_transfer_time
        );
        let after = cache_keys(&trip);
        assert_eq!(after[0], before[0]);
        assert_ne!(after[1], before[1]);
        assert_eq!(after[2], before[2]);
    }

    /// Moving a place changes the keys of the legs before and after it.
    #[test]
    fn moving_a_place_changes_its_two_legs() {
        let mut trip = trip_with_places(&FOUR_CITIES);
        let before = cache_keys(&trip);
        let potsdam = GeoCoordinates::from_degrees(52.391_3, 13.066_8).unwrap();
        let edited_place_id = place_id(&trip, 1);
        apply_edit(
            &mut trip,
            TripEdit::MovePlace {
                place_id: edited_place_id,
                coordinates: potsdam,
            },
        )
        .unwrap();
        let after = cache_keys(&trip);
        assert_ne!(after[0], before[0]);
        assert_ne!(after[1], before[1]);
        assert_eq!(after[2], before[2]);
    }

    /// Changing the nights at a place changes the keys of the legs after it.
    ///
    /// The later legs depart on other dates.
    #[test]
    fn changing_nights_changes_later_legs_only() {
        let mut trip = trip_with_places(&FOUR_CITIES);
        let before = cache_keys(&trip);
        let two_nights = PlaceStay::Nights(2.try_into().unwrap());
        let edited_place_id = place_id(&trip, 1);
        apply_edit(
            &mut trip,
            TripEdit::SetPlaceStay {
                place_id: edited_place_id,
                stay: two_nights,
            },
        )
        .unwrap();
        let after = cache_keys(&trip);
        assert_eq!(after[0], before[0]);
        assert_ne!(after[1], before[1]);
        assert_ne!(after[2], before[2]);
    }

    /// The namespace of a backend is part of the key.
    #[test]
    fn backend_namespace_separates_keys() {
        let trip = trip_with_places(&FOUR_CITIES);
        let input = &leg_planning_inputs(&trip)[0].input;
        assert_ne!(input.cache_key(1), input.cache_key(2));
    }

    /// A price weight of zero keeps the key, and a larger one changes it.
    ///
    /// Results that were planned at weight zero stay in the cache.
    #[test]
    fn a_zero_price_weight_keeps_the_key_and_a_larger_one_changes_it() {
        let mut trip = trip_with_places(&FOUR_CITIES);
        let without_price = leg_planning_inputs(&trip)[0].input.clone();
        trip.preferences.price_weight = PriceWeight::FRUGAL;
        let frugal = leg_planning_inputs(&trip)[0].input.clone();
        // The encoding of an input without a weight is the encoding the input had before the
        // weight existed, so cached results planned at weight zero survive.
        let before_prices = postcard::to_stdvec(&(
            &without_price.departure,
            &without_price.arrival,
            &without_price.departure_date,
            &without_price.travel_mode,
            &without_price.minimum_transfer_time,
            &without_price.pass_policy,
            &without_price.transfer_aversion,
            &without_price.chosen_journey,
        ))
        .unwrap();
        assert_eq!(without_price.key_bytes(), before_prices);
        assert_ne!(frugal.key_bytes(), before_prices);
        assert_ne!(without_price.cache_key(1), frugal.cache_key(1));
    }

    /// Legs that are joined by same-day stops.
    mod chains {
        use btt_model::{DurationMinutes, PlaceStay, TripEdit, apply_edit};

        use crate::input::{LegChainInput, SameDayStop, leg_chain_inputs};
        use crate::input_testing::{FOUR_CITIES, place_id, trip_with_places};

        /// A same-day stay joins the two legs around the place into one chain.
        ///
        /// The arrival of the first leg limits when the second one can leave, so the planner
        /// plans them together.
        #[test]
        fn a_same_day_stay_joins_two_legs() {
            let mut trip = trip_with_places(&FOUR_CITIES);
            assert_eq!(leg_chain_inputs(&trip).len(), 3);
            let edited_place_id = place_id(&trip, 1);
            apply_edit(
                &mut trip,
                TripEdit::SetPlaceStay {
                    place_id: edited_place_id,
                    stay: PlaceStay::SameDay {
                        stay_range_override: None,
                        prefers_longer_stay: false,
                    },
                },
            )
            .unwrap();
            let chains = leg_chain_inputs(&trip);
            assert_eq!(chains.len(), 2);
            let chain: &LegChainInput = &chains[0];
            assert_eq!(chain.legs.len(), 2);
            assert_eq!(
                chain.stops[..],
                [SameDayStop {
                    stay_range: trip.preferences.default_same_day_stay,
                    prefers_longer_stay: false,
                    has_departure_window: false,
                }]
            );
        }

        /// The key of a leg in a chain covers every leg of the chain.
        ///
        /// A change to one leg of a chain can change the best journeys of the others.
        #[test]
        fn a_leg_of_a_chain_has_a_key_over_the_whole_chain() {
            let mut trip = trip_with_places(&FOUR_CITIES);
            let single = &leg_chain_inputs(&trip)[0];
            assert_eq!(
                single.leg_cache_key(1, 0),
                single.legs[0].input.cache_key(1)
            );

            let edited_place_id = place_id(&trip, 1);
            apply_edit(
                &mut trip,
                TripEdit::SetPlaceStay {
                    place_id: edited_place_id,
                    stay: PlaceStay::SameDay {
                        stay_range_override: None,
                        prefers_longer_stay: false,
                    },
                },
            )
            .unwrap();
            let before = leg_chain_inputs(&trip)[0].leg_cache_key(1, 0);
            let arrival_place_id = place_id(&trip, 2);
            apply_edit(
                &mut trip,
                TripEdit::SetLegMinimumTransferTime {
                    arrival_place_id,
                    minimum_transfer_time: Some(DurationMinutes(30)),
                },
            )
            .unwrap();
            assert_ne!(leg_chain_inputs(&trip)[0].leg_cache_key(1, 0), before);
        }
    }
}
