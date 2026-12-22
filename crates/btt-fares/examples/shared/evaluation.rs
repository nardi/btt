//! Helpers that the examples share to score the price model on live prices.

use btt_fares::RideFacts;
use btt_model::RunDescription;

/// The largest ratio between the high and the low end of a range that the app shows as one
/// amount, the same as `NARROW_RANGE_RATIO` of the interface.
const NARROW_RANGE_RATIO: f64 = 1.06;

/// The width in euros that a range can always have and still show as one amount, the same as
/// `NARROW_RANGE_MINIMUM_CENTS` of the interface.
const NARROW_RANGE_MINIMUM_EURO: f64 = 0.20;

/// The largest width in euros of a range that shows as one amount, the same as
/// `NARROW_RANGE_MAXIMUM_CENTS` of the interface.
const NARROW_RANGE_MAXIMUM_EURO: f64 = 4.00;

/// Returns whether the app shows a range from `low` to `high` euros as one amount, by the same
/// rule as `roundEstimate` of the interface.
pub fn is_narrow(low: f64, high: f64) -> bool {
    let largest_width = (NARROW_RANGE_RATIO - 1.0) * low;
    let largest_width = largest_width.clamp(NARROW_RANGE_MINIMUM_EURO, NARROW_RANGE_MAXIMUM_EURO);
    low > 0.0 && high - low <= largest_width
}

/// Returns the facts of the rides of a run with its end stations, so that the model can use
/// earlier prices of the route. The day is left out, as in the scores without it, so a price
/// does not lean on a run on the same trains and day.
pub fn route_facts(run: &RunDescription) -> Vec<RideFacts<'_>> {
    RideFacts::of_run(run)
        .into_iter()
        .map(|ride| RideFacts { date: None, ..ride })
        .collect()
}
