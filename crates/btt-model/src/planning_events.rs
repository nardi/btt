//! The events that a planning session sends to the frontend.
//!
//! An event contains planned journeys or a whole trip, and a trip contains journeys that the
//! traveller picked. The events are in a module of their own, so that the module for the planned
//! journeys does not have to import the trip.

use serde::{Deserialize, Serialize};
use specta::Type;

use crate::itinerary::TripPlaceId;
use crate::plan::{LegExtras, LegPlanningResult, NearbyDaySuggestion};
use crate::trip::Trip;

/// Messages from a planning session to the frontend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Type)]
pub enum PlanningSessionEvent {
    /// The trip changed outside the frontend, for example when reverse geocoding named a place.
    TripChanged(Box<Trip>),
    /// A run started. Legs it replans are pending until their `LegPlanned` event.
    PlanningStarted {
        /// Identifies the run.
        run_id: PlanningRunId,
        /// Places whose arriving legs this run replans.
        replanned_arrival_place_ids: Vec<TripPlaceId>,
    },
    /// One leg of a run finished its main plan.
    LegPlanned {
        /// Identifies the run.
        run_id: PlanningRunId,
        /// Place at which the planned leg arrives.
        arrival_place_id: TripPlaceId,
        /// The planned journeys, or why there are none.
        result: LegPlanningResult,
        /// Whether a `LegExtrasPlanned` event for the leg is still to come, so the plan has no
        /// cheaper or faster journey and no pass options yet.
        #[serde(default)]
        extras_pending: bool,
    },
    /// Every leg of a run finished its main plan. The searches for the extras of the legs
    /// follow.
    PlanningFinished {
        /// Identifies the run.
        run_id: PlanningRunId,
    },
    /// The searches after the main plan of a leg finished. Sent for a leg whose `LegPlanned`
    /// event said they were pending, or whose plan from an earlier run still waited for them.
    LegExtrasPlanned {
        /// Identifies the run.
        run_id: PlanningRunId,
        /// Place at which the leg arrives.
        arrival_place_id: TripPlaceId,
        /// What the searches found.
        extras: Box<LegExtras>,
    },
    /// A day before or after a leg's date is much better for the leg. Sent after the extras
    /// of the legs, and a leg that is planned again loses its suggestion.
    NearbyDaySuggested {
        /// Identifies the run.
        run_id: PlanningRunId,
        /// Place at which the leg arrives.
        arrival_place_id: TripPlaceId,
        /// The better day.
        suggestion: NearbyDaySuggestion,
    },
}

/// Counts planning runs within one session. A newer run replaces the results of older ones.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Type,
)]
#[serde(transparent)]
pub struct PlanningRunId(pub u32);

#[cfg(test)]
mod tests {
    //! Demonstrations for the order of the runs and for the JSON form of the events, which the
    //! frontend reads.

    use std::num::NonZeroU32;

    use serde_json::json;

    use crate::itinerary::TripPlaceId;
    use crate::plan::{LegPlanningResult, NoJourneyReason};
    use crate::planning_events::{PlanningRunId, PlanningSessionEvent};

    /// The ID of a newer run is larger than the ID of an older run.
    #[test]
    fn a_newer_run_has_a_larger_id() {
        assert!(PlanningRunId(8) > PlanningRunId(7));
    }

    /// An event is an object with the name of the event as its only key.
    #[test]
    fn an_event_is_an_object_with_its_name() {
        let event = PlanningSessionEvent::PlanningStarted {
            run_id: PlanningRunId(7),
            replanned_arrival_place_ids: vec![TripPlaceId(NonZeroU32::new(2).unwrap())],
        };
        assert_eq!(
            serde_json::to_value(&event).unwrap(),
            json!({
                "PlanningStarted": { "run_id": 7, "replanned_arrival_place_ids": [2] }
            })
        );
    }

    /// A `LegPlanned` event without `extras_pending` has no extras to wait for.
    #[test]
    fn a_planned_leg_waits_for_no_extras_by_default() {
        let event: PlanningSessionEvent = serde_json::from_value(json!({
            "LegPlanned": {
                "run_id": 7,
                "arrival_place_id": 2,
                "result": { "NoJourneyFound": "NoConnectionInWindow" }
            }
        }))
        .unwrap();
        assert_eq!(
            event,
            PlanningSessionEvent::LegPlanned {
                run_id: PlanningRunId(7),
                arrival_place_id: TripPlaceId(NonZeroU32::new(2).unwrap()),
                result: LegPlanningResult::NoJourneyFound(NoJourneyReason::NoConnectionInWindow),
                extras_pending: false,
            }
        );
    }
}
