//! Feeds the live prices of tickets to the price model and keeps them in the database, so the
//! model starts from them again on the next start.

use btt_fares::RideFacts;
use btt_model::{LiveQuoteRequest, Price, PriceObservation};

use crate::live_quote_log::LiveQuoteOutcome;
use crate::state::AppState;

/// Days that a live price stays in the database. Forgetting has made older prices count for
/// almost nothing.
pub const OBSERVATION_LIFETIME_DAYS: u64 = 2 * 365;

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
    if let LiveQuoteOutcome::Quoted { price } = outcome {
        let observation = PriceObservation {
            run: run.clone(),
            price: price.low,
            original: price.original.clone(),
            looked_up_on: crate::commands::today_utc(),
            source: price.source.name.clone(),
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
    let mut model = state.fare_data.price_model.write();
    let started = std::time::Instant::now();
    for observation in &observations {
        model.observe(observation);
    }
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
    //! Demonstrations of how the price model learns from live prices.

    use btt_model::{
        EuroCents, LiveQuoteRequest, Price, PriceKind, PriceObservation, PriceSource,
        RideDescription, RunDescription, TravelClass, UnixTimeMinutes,
    };

    use crate::app_testing::MockDesktopApp;
    use crate::commands::today_utc;
    use crate::live_quote_log::LiveQuoteOutcome;
    use crate::price_learning::{
        OBSERVATION_LIFETIME_DAYS, learn_from_lookup, replay_observations,
    };

    /// Returns a train from Warsaw to Kraków that departs on a date at 08:00.
    fn run(departure_date: chrono::NaiveDate) -> RunDescription {
        RunDescription {
            from_station: "Warszawa Centralna".into(),
            to_station: "Kraków Główny".into(),
            local_departure: departure_date.and_hms_opt(8, 0, 0).unwrap(),
            rides: vec![RideDescription {
                operator: "pkp-intercity".into(),
                category: "IC".into(),
                from_country: Some("PL".into()),
                to_country: Some("PL".into()),
                distance_metres: 252_000,
                offers_berths: false,
                train: "IC 1300".into(),
            }],
        }
    }

    /// Returns the request of a ticket for one run.
    fn request(run: Option<RunDescription>) -> LiveQuoteRequest {
        LiveQuoteRequest {
            booking_link: "https://ebilet.intercity.pl/wyszukiwanie?time=10:00".into(),
            first_departure_time: UnixTimeMinutes(0),
            ride_count: 1,
            train_labels: Vec::new(),
            travel_class: TravelClass::Second,
            site_search: None,
            run,
            refresh: false,
            accommodation: None,
        }
    }

    /// Returns the outcome of a lookup that found a price.
    fn quoted(cents: u32) -> LiveQuoteOutcome {
        LiveQuoteOutcome::Quoted {
            price: Price {
                low: EuroCents(cents),
                high: EuroCents(cents),
                kind: PriceKind::Live,
                source: PriceSource {
                    name: "PKP Intercity booking site".into(),
                    note: "The lowest price.".into(),
                    as_of: Some(today_utc()),
                    page: None,
                },
                original: None,
            },
        }
    }

    /// A live price is saved for the next start, once for each run and day.
    #[test]
    fn a_live_price_is_saved_and_taught_to_the_model() {
        let app = MockDesktopApp::without_timetable("price-learning-save");
        let state = app.state();
        let request = request(Some(run(today_utc() + chrono::Days::new(10))));
        // The model of the app already has the prices that it ships with.
        let shipped_count = state.fare_data.price_model.read().observation_count();

        learn_from_lookup(&state, &request, &quoted(1500));
        learn_from_lookup(&state, &request, &quoted(1500));

        let saved = state.storage.list_price_observations().unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].price, EuroCents(1500));
        let count = state.fare_data.price_model.read().observation_count();
        assert_eq!(count, shipped_count + 1);
    }

    /// A request without a run is for a fare that the model does not predict.
    #[test]
    fn a_request_without_a_run_teaches_nothing() {
        let app = MockDesktopApp::without_timetable("price-learning-no-run");
        let state = app.state();

        let estimate = learn_from_lookup(&state, &request(None), &quoted(1500));

        assert!(estimate.is_none());
        assert!(state.storage.list_price_observations().unwrap().is_empty());
    }

    /// A start deletes the prices that are older than their lifetime and replays the others.
    #[test]
    fn a_start_replays_the_prices_that_are_still_recent() {
        let app = MockDesktopApp::without_timetable("price-learning-replay");
        let state = app.state();
        let old_day = today_utc() - chrono::Days::new(OBSERVATION_LIFETIME_DAYS + 1);
        for looked_up_on in [old_day, today_utc()] {
            let observation = PriceObservation {
                run: run(looked_up_on + chrono::Days::new(10)),
                price: EuroCents(1500),
                original: None,
                looked_up_on,
                source: "PKP Intercity booking site".into(),
            };
            state.storage.store_price_observation(&observation).unwrap();
        }

        // The model of the app already has the prices that it ships with.
        let shipped_count = state.fare_data.price_model.read().observation_count();

        replay_observations(&state);

        assert_eq!(state.storage.list_price_observations().unwrap().len(), 1);
        let count = state.fare_data.price_model.read().observation_count();
        assert_eq!(count, shipped_count + 1);
    }
}
