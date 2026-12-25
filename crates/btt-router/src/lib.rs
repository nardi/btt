//! RAPTOR journey search over a timetable bundle.
//!
//! The search follows RAPTOR by Delling, Pajor and Werneck, with two extensions. All candidate
//! stations of the departure place start together. Range search runs the rounds once per
//! departure time in a window, from the latest to the earliest, without resetting the labels.
//! Lower bounds on the time to the arrival place prune labels that cannot beat the best known
//! arrival, as in nigiri. A second search keeps the journey cost as a criterion, as McRAPTOR
//! does, for costs that do not follow travel time.
//!
//! `index` derives the data from a bundle that all queries share, including the graph of
//! `lower_bound`. `search` has the plain search, the query and journey types and the trip
//! lookups. `cost_search` has the search by cost, and `latest_arrival` searches backwards from
//! the arrival place to prune it.

#[cfg(test)]
mod bundle_testing;
mod cost_search;
mod index;
mod latest_arrival;
mod lower_bound;
mod search;

pub use cost_search::search_leg_journeys_by_cost;
pub use index::SearchIndex;

pub use cost_search::{
    CostParetoJourneySet, CostSearchBuffers, CostedJourney, JourneyCostModel, MAXIMUM_TRAVEL_DAYS,
    PreviousRide,
};

pub use search::{
    AllowEveryRide, CandidateStation, MinutesSinceBundleStart, ParetoJourneySet, RaptorJourney,
    RaptorLegQuery, RaptorRide, RaptorSearchBuffers, RideFilter, search_leg_journeys,
};
