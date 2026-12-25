//! Plans the legs of a trip and streams the results to the frontend.
//!
//! The `session` module plans the legs of one open trip again after each change and keeps their
//! results. The `input` module defines what the planning of a leg depends on. The `backend`
//! module contains the backends that can plan a leg. The backend that the app uses is in
//! `bundle_router`, which searches a timetable bundle with the RAPTOR router.
//!
//! The bundle router ranks journeys by one cost in minutes from the `scoring` module, and it
//! takes their prices from a `JourneyPricer` that the caller provides. The other modules
//! contain parts of its work, such as chains of legs with same-day stops, the names of
//! operators, the local search for places and the explanation of a plan for problem reports.

pub mod backend;
pub mod bundle_router;
#[cfg(test)]
mod bundle_testing;
mod chain;
mod cost_model;
pub mod explanation;
pub mod input;
#[cfg(test)]
mod input_testing;
mod layout_links;
pub mod operators;
pub mod place_search;
mod pricing;
mod ride_path;
mod runtime;
pub mod scoring;
pub mod session;
#[cfg(test)]
mod stub;

// The session that plans a trip, and the traits that connect it to the app.
pub use session::{
    DEFAULT_PLANNING_DEBOUNCE, LegResultStore, NoLegResultStore, PlanningEventSink,
    TripPlanningSession,
};

// The backends that plan a leg.
pub use backend::LegPlanningBackend;
pub use bundle_router::{FareSampleRide, TimetableBundleRouter};

// What a leg needs for planning.
pub use input::{
    IdentifiedLegInput, LegCacheKey, LegChainInput, LegEndpoint, LegPlanningInput, SameDayStop,
    leg_chain_inputs, leg_planning_inputs,
};

// The prices of journeys.
pub use pricing::{
    JourneyPricer, NoPrice, RidePassRow, RidePassTable, RidePriceClass, RidePriceRow,
    RidePriceTable,
};

// Other data that the backends give their callers.
pub use explanation::{CandidateExplanation, LegExplanation, RankedJourneyExplanation};
pub use operators::OperatorEnd;
pub use place_search::PlaceIndex;
pub use ride_path::REGIONAL_CATEGORIES;
