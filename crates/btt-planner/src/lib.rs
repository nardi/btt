//! Plans the legs of a trip and streams the results to the frontend.

pub mod backend;
pub mod bundle_router;
mod chain;
mod cost_model;
pub mod explanation;
pub mod input;
mod late_arrivals;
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
mod track_graph;

pub use backend::LegPlanningBackend;
pub use bundle_router::{
    FareSampleDesign, FareSampleRide, StationPairCount, TimetableBundleRouter,
};
pub use explanation::{CandidateExplanation, LegExplanation, RankedJourneyExplanation};
pub use input::{
    IdentifiedLegInput, LegCacheKey, LegChainInput, LegEndpoint, LegPlanningInput, SameDayStop,
    leg_chain_inputs, leg_planning_inputs,
};
pub use late_arrivals::{added_delay, delayed_chain};
pub use operators::OperatorEnd;
pub use place_search::PlaceIndex;
pub use pricing::{
    JourneyPricer, NoPrice, PriceMode, RidePassRow, RidePassTable, RidePriceClass, RidePriceCurve,
    RidePriceCurveRequest,
};
pub use ride_path::REGIONAL_CATEGORIES;
pub use session::{
    DEFAULT_PLANNING_DEBOUNCE, LegResultStore, NoLegResultStore, PlanningEventSink,
    TripPlanningSession,
};
