//! Feeds the live prices of tickets to the price model and keeps them in the database, so the
//! model starts from them again on the next start.

use std::sync::{Mutex, PoisonError};

use btt_fares::{PriceBook, RideFacts};
use btt_model::{LiveQuoteRequest, Price, PriceObservation, RunDescription};
use rustc_hash::FxHashMap;

use crate::state::AppState;
use crate::ticket_report::LiveQuoteOutcome;

/// Days that a live price stays in the database. Forgetting has made older prices count for
/// almost nothing.
pub const OBSERVATION_LIFETIME_DAYS: u64 = 2 * 365;

/// The estimate for each run with a live price, from before the price model learned that price.
/// After that, each estimate of the model for the run includes the live price.
#[derive(Default)]
pub struct FirstEstimates(Mutex<FxHashMap<RunDescription, Price>>);

impl FirstEstimates {
    /// Returns the first estimate for a run. If the run has none, this keeps the current price of
    /// `price_book`, so call this before the price model learns the live price.
    pub fn find_or_create(&self, run: &RunDescription, price_book: &PriceBook) -> Price {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(run.clone())
            .or_insert_with(|| price_book.price_run(&RideFacts::of_run(run)))
            .clone()
    }
}

/// Returns what the price model estimates for the ticket of a request, and teaches the model
/// the live price when the lookup found one. The estimate comes first, so a problem report
/// shows how far off the model was.
///
/// A request without a run is for a traveller whose fare the model does not predict, and then
/// this does nothing. A price for a departure that the database already has from the same day
/// is not learned twice.
pub fn learn_from_lookup(
    state: &AppState,
    request: &LiveQuoteRequest,
    outcome: &LiveQuoteOutcome,
) -> Option<Price> {
    let run = request.run.as_ref()?;
    let rides = RideFacts::of_run(run);
    let estimate = state.fare_data.price_model.read().price(&rides);
    if let LiveQuoteOutcome::Quoted { price, fare_kind } = outcome {
        let observation = PriceObservation {
            run: run.clone(),
            price: price.low,
            original: price.original.clone(),
            looked_up_on: crate::commands::today_utc(),
            source: price.source.name.clone(),
            fare_kind: *fare_kind,
        };
        match state.storage.store_price_observation(&observation) {
            Ok(true) => {
                state.fare_data.price_model.write().observe(&observation);
            }
            Ok(false) => {}
            Err(error) => tracing::warn!(%error, "could not save a live price for the price model"),
        }
    }
    estimate
}

/// Teaches the price model the live prices in the database, after deleting those that are too
/// old to matter, and moves the model to today.
pub fn replay_observations(state: &AppState) {
    let today = crate::commands::today_utc();
    let oldest = today
        .checked_sub_days(chrono::Days::new(OBSERVATION_LIFETIME_DAYS))
        .unwrap_or(today);
    if let Err(error) = state.storage.delete_price_observations_before(oldest) {
        tracing::warn!(%error, "could not delete old live prices");
    }
    let observations = state
        .storage
        .list_price_observations()
        .unwrap_or_else(|error| {
            tracing::warn!(%error, "could not read the live prices for the price model");
            Vec::new()
        });
    let started = std::time::Instant::now();
    for observation in &observations {
        // The app shows no prices of trains that have left.
        if observation.run.local_departure.date() >= today {
            state
                .first_estimates
                .find_or_create(&observation.run, &state.price_book);
        }
        state.fare_data.price_model.write().observe(observation);
    }
    let mut model = state.fare_data.price_model.write();
    model.advance_to(today);
    tracing::info!(
        replayed = observations.len(),
        learned = model.observation_count(),
        milliseconds = started.elapsed().as_millis(),
        "the price model learned from the saved live prices"
    );
}

#[cfg(test)]
mod tests {
    use btt_fares::FareData;
    use btt_model::{EuroCents, FareKind, RideDescription};
    use chrono::NaiveDate;

    use super::*;

    #[test]
    fn the_first_estimate_does_not_include_the_live_price() {
        let fare_data = FareData::bundled().unwrap();
        let price_book = PriceBook::from_data(&fare_data);
        let departure_day = NaiveDate::from_ymd_opt(2027, 2, 1).unwrap();
        let run = RunDescription {
            from_station: "Berlin Hbf".into(),
            to_station: "München Hbf".into(),
            local_departure: departure_day.and_hms_opt(9, 0, 0).unwrap(),
            rides: vec![RideDescription {
                operator: "DB Fernverkehr AG".into(),
                category: "ICE".into(),
                from_country: Some("DE".into()),
                to_country: Some("DE".into()),
                distance_metres: 620_000,
                offers_berths: false,
                train: "ICE 501".into(),
                track_length: None,
                from_region: "".into(),
            }],
        };
        let first_estimates = FirstEstimates::default();
        let estimate = first_estimates.find_or_create(&run, &price_book);
        fare_data.price_model.write().observe(&PriceObservation {
            run: run.clone(),
            price: EuroCents(estimate.high.0 * 2),
            original: None,
            looked_up_on: departure_day.pred_opt().unwrap(),
            source: "DB booking site".into(),
            fare_kind: FareKind::Unknown,
        });
        assert!(price_book.price_run(&RideFacts::of_run(&run)).high > estimate.high);
        assert_eq!(first_estimates.find_or_create(&run, &price_book), estimate);
    }
}
