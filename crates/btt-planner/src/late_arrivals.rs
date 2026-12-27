//! The departure dates of legs after a late arrival. A leg's input has the date that follows
//! from the nights and night trains of the itinerary. A journey can arrive later than that, so
//! the chains after it leave later too. The dates depend on plans, which is why they are not
//! part of the chain inputs.

use btt_model::{LegPlan, LegPlanningResult};
use chrono::{DateTime, Days, NaiveDate};
use chrono_tz::Tz;

use crate::input::LegChainInput;

/// Hour at which a new day of travel starts. A traveller who arrives before it still has that
/// night ahead, so the arrival counts as the day before.
const NEW_DAY_HOUR: i64 = 4;

/// Returns the day that the arrival of a plan's chosen journey counts as, or `None` for an
/// unknown time zone.
fn arrival_day(plan: &LegPlan) -> Option<NaiveDate> {
    let ride = plan.chosen_journey.last_ride();
    let station = plan
        .station_table
        .get(usize::from(ride.alighting_station.0))?;
    let zone: Tz = station.time_zone.parse().ok()?;
    let seconds = (i64::from(ride.arrival_time.0) - NEW_DAY_HOUR * 60) * 60;
    Some(
        DateTime::from_timestamp(seconds, 0)?
            .with_timezone(&zone)
            .date_naive(),
    )
}

/// Returns the days by which the chains after a chain leave later than their own dates, on top
/// of the delay that the chain itself already has. `results` are the plans of the chain's legs
/// in order. A leg without a journey adds nothing.
pub fn added_delay<'a>(
    chain: &LegChainInput,
    results: impl IntoIterator<Item = &'a LegPlanningResult>,
) -> u64 {
    chain
        .legs
        .iter()
        .zip(results)
        .filter_map(|(leg, result)| {
            let LegPlanningResult::Found(plan) = result else {
                return None;
            };
            let expected = leg
                .input
                .departure_date
                .checked_add_days(Days::new(u64::from(leg.input.travel_mode.is_overnight())))?;
            u64::try_from((arrival_day(plan)? - expected).num_days()).ok()
        })
        .max()
        .unwrap_or(0)
}

/// Returns a chain with every leg a number of days later. The traveller's picks stay, because a
/// pick made on a delayed leg names a train on the delayed date.
#[must_use]
pub fn delayed_chain(chain: &LegChainInput, days: u64) -> LegChainInput {
    let mut delayed = chain.clone();
    for leg in &mut delayed.legs {
        // A date at the end of the calendar stays where it is.
        leg.input.departure_date = leg
            .input
            .departure_date
            .checked_add_days(Days::new(days))
            .unwrap_or(leg.input.departure_date);
    }
    delayed
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use btt_geo::TimeZoneFinder;
    use btt_model::UnixTimeMinutes;

    use super::*;
    use crate::input::tests::{FOUR_CITIES, trip_with_places};
    use crate::stub::StubBackend;

    /// Returns the delay that the first leg of the four cities adds when its train arrives at
    /// an hour of the day after it departs, in the local time of Berlin.
    fn delay_after_arrival_next_day(hour: i64) -> u64 {
        let trip = trip_with_places(&FOUR_CITIES);
        let chain = crate::input::leg_chain_inputs(&trip)[0].clone();
        let stub = StubBackend::new(Arc::new(TimeZoneFinder::new()));
        let LegPlanningResult::Found(mut plan) = stub.plan_leg(&chain.legs[0].input) else {
            panic!("the stub always finds a journey");
        };
        // The trip starts on 1 October 2026, when Berlin is two hours ahead of UTC.
        let next_day = chain.legs[0].input.departure_date.succ_opt().unwrap();
        let midnight = next_day.and_hms_opt(0, 0, 0).unwrap().and_utc().timestamp() / 60;
        plan.chosen_journey.first_ride.arrival_time =
            UnixTimeMinutes(u32::try_from(midnight + (hour - 2) * 60).unwrap());
        added_delay(&chain, [&LegPlanningResult::Found(plan)])
    }

    #[test]
    fn an_arrival_in_the_small_hours_counts_as_the_day_before() {
        assert_eq!(delay_after_arrival_next_day(3), 0);
        assert_eq!(delay_after_arrival_next_day(4), 1);
        assert_eq!(delay_after_arrival_next_day(25), 1);
        assert_eq!(delay_after_arrival_next_day(28), 2);
    }
}
