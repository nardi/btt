//! Finds the cheapest tickets for the trains of a trip.
//!
//! The crate does no network work, so it runs on fixtures in tests. `ticket_planning` takes the
//! rides that the planner chose, the traveller and the ticket preferences, and returns a
//! `TicketPlan` with the ways to cover every ride. `rides` converts the journeys of the planner
//! to rides, `optimizer` finds the cheapest tickets for them, and `links` builds the links to
//! the places that sell them. `pass_plan` chooses between single tickets and a pass
//! over all legs of a trip.

mod links;
mod optimizer;
mod pass_plan;
mod rides;
mod ticket_planning;
#[cfg(test)]
mod ticket_testing;

pub use links::{
    INTERRAIL_PASS_PAGE, Passengers, italo_link, italo_search_url, pass_link, shop_link,
};
pub use optimizer::{Problem, Settings, total_of};
pub use pass_plan::{LegOption, LegToPlan, TripScenario, TripToPlan, pass_scenarios, solve};
pub use rides::{RideInput, pricing_rides_of_journey, ride_input, rides_of_journey};
pub use ticket_planning::{
    TicketRequest, journey_price, journey_price_on_pass, pass_cents_for_class, plan_tickets,
};
