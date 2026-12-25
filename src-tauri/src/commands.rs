//! Commands the frontend calls.
//!
//! `tauri-specta` generates their TypeScript wrappers.

// Tauri passes `State` and other arguments by value, which the command signatures must match.
#![allow(clippy::needless_pass_by_value)]

use btt_model::edit::NewTripPlace;
use btt_model::{
    EuroCents, EuroRange, GeoCoordinates, LiveQuote, LiveQuoteRequest, PassScenario,
    PassScenarioLeg, PlaceInsertionPoint, PlaceSearchResult, PlanningSessionEvent,
    StationSearchRadius, StrategyKind, TicketLeg, TicketPlan, TicketPreferences, Traveller,
    TravellerId, Trip, TripEdit, TripEditOutcome, TripId, TripSummary,
};
use chrono::NaiveDate;
use smol_str::SmolStr;
use tauri::ipc::Channel;
use tauri::{AppHandle, Runtime, State};

use btt_backend::place_naming::provisional_place_name;
use btt_backend::tickets::{first_traveller, plan_trip_pass_scenarios, plan_trip_tickets};
use btt_model::CommandError;

use crate::live_quote_log::{LiveQuoteOutcome, log_lookup};
use crate::place_naming::name_provisional_places;
use crate::state::AppState;

/// Returns a summary of every stored trip, most recently changed first.
#[tauri::command]
#[specta::specta]
pub fn list_trips(state: State<'_, AppState>) -> Result<Vec<TripSummary>, CommandError> {
    Ok(state.storage.list_trips()?)
}

/// Creates and stores an empty trip.
#[tauri::command]
#[specta::specta]
pub fn create_trip(
    state: State<'_, AppState>,
    name: SmolStr,
    start_date: NaiveDate,
) -> Result<Trip, CommandError> {
    state.check_start_date(start_date)?;
    let trip = Trip::new(name, start_date);
    state.storage.save_trip(&trip)?;
    Ok(trip)
}

/// Opens a trip for editing and starts planning it. Planning events go to `events`.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn open_trip(
    state: State<'_, AppState>,
    trip_id: TripId,
    events: Channel<PlanningSessionEvent>,
) -> Result<Trip, CommandError> {
    let trip = state
        .storage
        .load_trip(trip_id)?
        .ok_or(CommandError::TripNotFound(trip_id))?;
    state.open_trip(trip.clone(), events)?;
    Ok(trip)
}

/// Stops planning a trip.
#[tauri::command]
#[specta::specta]
pub fn close_trip(state: State<'_, AppState>, trip_id: TripId) {
    state.open_trips().remove(&trip_id);
}

/// Applies an edit to an open trip, saves it and replans the legs it changed.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn apply_trip_edit<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    trip_id: TripId,
    edit: TripEdit,
) -> Result<TripEditOutcome, CommandError> {
    let outcome = state.apply_edit_from_frontend(trip_id, edit)?;
    name_provisional_places(&app, &outcome.trip);
    Ok(outcome)
}

/// Takes back the most recent edit of an open trip. Returns `None` when there is nothing to
/// undo.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn undo_trip_edit<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    trip_id: TripId,
) -> Result<Option<TripEditOutcome>, CommandError> {
    let outcome = state.undo_edit(trip_id)?;
    // A place restored with its provisional name gets a name from reverse geocoding again.
    if let Some(outcome) = &outcome {
        name_provisional_places(&app, &outcome.trip);
    }
    Ok(outcome)
}

/// Applies the most recently undone edit of an open trip again. Returns `None` when there is
/// nothing to redo.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn redo_trip_edit<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    trip_id: TripId,
) -> Result<Option<TripEditOutcome>, CommandError> {
    let outcome = state.redo_edit(trip_id)?;
    if let Some(outcome) = &outcome {
        name_provisional_places(&app, &outcome.trip);
    }
    Ok(outcome)
}

/// Adds a place where the user clicked on the map, at the position in the itinerary that adds
/// the least distance. The place gets a name from its coordinates until reverse geocoding finds
/// the town.
///
/// Async, so it runs on the Tokio runtime the planning session spawns its tasks on.
#[tauri::command]
#[specta::specta]
pub async fn add_place_at_coordinates<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, AppState>,
    trip_id: TripId,
    coordinates: GeoCoordinates,
) -> Result<TripEditOutcome, CommandError> {
    let edit = TripEdit::AddPlace {
        place: NewTripPlace {
            name: provisional_place_name(coordinates),
            coordinates,
            station_search_radius: StationSearchRadius::DEFAULT,
        },
        insert_at: PlaceInsertionPoint::LeastAddedDistance,
    };
    let outcome = state.apply_edit_from_frontend(trip_id, edit)?;
    name_provisional_places(&app, &outcome.trip);
    Ok(outcome)
}

/// Deletes a trip and stops planning it.
#[tauri::command]
#[specta::specta]
pub fn delete_trip(state: State<'_, AppState>, trip_id: TripId) -> Result<(), CommandError> {
    state.open_trips().remove(&trip_id);
    state.storage.delete_trip(trip_id)?;
    Ok(())
}

/// Returns every traveller profile.
#[tauri::command]
#[specta::specta]
pub fn list_travellers(state: State<'_, AppState>) -> Result<Vec<Traveller>, CommandError> {
    Ok(state.storage.list_travellers()?)
}

/// Inserts a traveller profile, or replaces the one with the same ID.
#[tauri::command]
#[specta::specta]
pub fn save_traveller(
    state: State<'_, AppState>,
    traveller: Traveller,
) -> Result<(), CommandError> {
    state.storage.save_traveller(&traveller)?;
    Ok(())
}

/// Deletes a traveller profile.
#[tauri::command]
#[specta::specta]
pub fn delete_traveller(
    state: State<'_, AppState>,
    traveller_id: TravellerId,
) -> Result<(), CommandError> {
    state.storage.delete_traveller(traveller_id)?;
    Ok(())
}

/// Returns today's date in UTC, which is close enough to decide whether sales have opened.
pub(crate) fn today_utc() -> NaiveDate {
    let seconds = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| i64::try_from(elapsed.as_secs()).unwrap_or(0));
    chrono::DateTime::from_timestamp(seconds, 0)
        .map_or(NaiveDate::MIN, |moment| moment.date_naive())
}

/// Finds the cheapest tickets for the journeys of a trip's legs, for the first traveller of the
/// trip.
#[tauri::command]
#[specta::specta]
pub fn plan_tickets(
    state: State<'_, AppState>,
    trip_id: TripId,
    legs: Vec<TicketLeg>,
) -> Result<TicketPlan, CommandError> {
    let preferences = state
        .open_trips()
        .get(&trip_id)
        .map(|open_trip| open_trip.trip.preferences.clone())
        .ok_or(CommandError::TripNotOpen(trip_id))?;
    let travellers = state.storage.list_travellers()?;
    let traveller = first_traveller(&preferences, &travellers);
    let plan = plan_trip_tickets(
        &legs,
        &preferences,
        traveller,
        today_utc(),
        &state.fare_data,
        &state.price_book,
    );
    state
        .ticket_plans
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(
            trip_id,
            btt_backend::problem_report::TicketPlanRecord {
                created_at: chrono::Local::now().to_rfc3339(),
                legs,
                traveller: traveller.cloned(),
                preferences: preferences.ticket_preferences.clone(),
                plan: plan.clone(),
            },
        );
    Ok(plan)
}

/// Chooses how to cover a trip's legs: single tickets everywhere, and the best one or two
/// passes with the legs that ride on their travel days. The legs come in travel order, and
/// the scenarios come sorted, the lowest weighted total first. The first traveller of the trip
/// prices the passes.
#[tauri::command]
#[specta::specta]
pub fn plan_pass_scenarios(
    state: State<'_, AppState>,
    trip_id: TripId,
    legs: Vec<PassScenarioLeg>,
) -> Result<Vec<PassScenario>, CommandError> {
    let preferences = state
        .open_trips()
        .get(&trip_id)
        .map(|open_trip| open_trip.trip.preferences.clone())
        .ok_or(CommandError::TripNotOpen(trip_id))?;
    let travellers = state.storage.list_travellers()?;
    let traveller = first_traveller(&preferences, &travellers);
    Ok(plan_trip_pass_scenarios(
        &legs,
        &preferences,
        traveller,
        &state.fare_data,
    ))
}

/// Asks the booking site named in a ticket's booking link for the live price of the ticket.
///
/// Returns `LiveQuote::Unavailable` when the site shows the trip and sells no ticket for it.
/// Returns `LiveQuote::Similar` when the site has no trip with the planned trains and sells one
/// that is alike.
/// Returns `None` when the site is not one the app reads, a failure of the site leaves no price,
/// or the site has no trip at the time. The site's answers are kept for half an hour, and
/// requests are spaced out and paused after a failure. Every lookup goes into a log that
/// problem reports include.
#[tauri::command]
#[specta::specta]
pub async fn fetch_live_quote(
    state: State<'_, AppState>,
    request: LiveQuoteRequest,
) -> Result<Option<LiveQuote>, CommandError> {
    Ok(quote_ticket(&state, &request).await)
}

/// Looks up the live price of a ticket the way `fetch_live_quote` describes, teaches the price
/// model from it and logs the lookup.
async fn quote_ticket(state: &AppState, request: &LiveQuoteRequest) -> Option<LiveQuote> {
    let (outcome, site_answer) = crate::quote_refresh::with_refresh(
        request.refresh,
        crate::ticket_report::look_up(state, request),
    )
    .await;
    let model_estimate = crate::price_learning::learn_from_lookup(state, request, &outcome);
    let quote = match &outcome {
        LiveQuoteOutcome::Quoted { price } => Some(LiveQuote::Priced(price.clone())),
        LiveQuoteOutcome::NotSold => Some(LiveQuote::Unavailable),
        LiveQuoteOutcome::SimilarTrip(similar) => Some(LiveQuote::Similar(similar.clone())),
        _ => None,
    };
    let mut log = state
        .live_quote_log
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    log_lookup(&mut log, request, outcome, site_answer, model_estimate);
    quote
}

/// Returns the price of a journey's single tickets with the live prices of the booking sites in
/// place of the estimates, for the planner to rank the journey by. The tickets are the ones
/// the planner's estimate holds: one adult in second class on the cheapest single tickets and
/// the night accommodation. Returns `None` when the trip turns live prices off or no site gave a
/// price, in which case the estimate stands.
///
/// Every ticket is one lookup, spaced out and paused like those of `fetch_live_quote`, so this
/// takes seconds.
#[tauri::command]
#[specta::specta]
pub async fn live_journey_price(
    state: State<'_, AppState>,
    trip_id: TripId,
    leg: TicketLeg,
) -> Result<Option<EuroRange>, CommandError> {
    let live_prices = state
        .open_trips()
        .get(&trip_id)
        .map(|open_trip| open_trip.trip.preferences.ticket_preferences.live_prices)
        .ok_or(CommandError::TripNotOpen(trip_id))?;
    if !live_prices {
        return Ok(None);
    }
    let preferences = TicketPreferences::default();
    let plan = btt_ticketing::plan_tickets(
        &btt_ticketing::TicketRequest {
            rides: btt_ticketing::rides_of_journey(
                leg.arrival_place_id,
                &leg.journey,
                &leg.stations,
            ),
            traveller: None,
            preferences: &preferences,
            today: today_utc(),
        },
        &state.fare_data,
        &state.price_book,
    );
    let Some(strategy) = plan
        .strategies
        .iter()
        .find(|strategy| strategy.kind == StrategyKind::SingleTickets)
    else {
        return Ok(None);
    };
    let (mut low, mut middle, mut high) = (0_u64, 0_u64, 0_u64);
    let mut any_live = false;
    for item in &strategy.items {
        let mut price = item.price.clone();
        if let Some(request) = &item.live_quote_request
            && let Some(LiveQuote::Priced(live)) = quote_ticket(&state, request).await
        {
            price = live;
            any_live = true;
        }
        low += u64::from(price.low.0);
        middle += u64::from(price.middle().0);
        high += u64::from(price.high.0);
    }
    if !any_live {
        return Ok(None);
    }
    let to_cents = |cents: u64| EuroCents(u32::try_from(cents).unwrap_or(u32::MAX));
    Ok(EuroRange::new(to_cents(low), to_cents(middle), to_cents(high)).ok())
}

/// Searches cities and stations by name in the timetable and the dictionary of cities, without
/// a network connection.
#[tauri::command]
#[specta::specta]
pub async fn search_places(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<PlaceSearchResult>, CommandError> {
    Ok(state.with_place_index(|index| index.search(&query)))
}

/// Searches settlements and railway stations by name with Photon. Returns only the results that
/// `search_places` does not return for the same query. Answers repeated searches from the cache.
#[tauri::command]
#[specta::specta]
pub async fn search_places_online(
    state: State<'_, AppState>,
    query: String,
) -> Result<Vec<PlaceSearchResult>, CommandError> {
    let normalized_query = query.trim().to_lowercase();
    if normalized_query.is_empty() {
        return Ok(Vec::new());
    }
    let request_key = format!("search:{}:{normalized_query}", state.language);
    let online_results = if let Some(cached) = state.storage.cached_place_search(&request_key)? {
        cached
    } else {
        let results = state
            .photon
            .search(&normalized_query, &state.language)
            .await
            .map_err(|error| CommandError::PlaceSearch {
                message: error.to_string(),
            })?
            .into_vec();
        state.storage.store_place_search(&request_key, &results)?;
        results
    };
    Ok(state.with_place_index(|index| index.online_extras(&query, online_results)))
}

#[cfg(test)]
mod tests {
    //! Demonstrations of the commands about trips, travellers, tickets and places.

    use btt_model::{CommandError, TripEdit};

    use crate::app_testing::{MockDesktopApp, WARSAW, add_place, coordinates, event_channel};
    use crate::commands::{
        add_place_at_coordinates, apply_trip_edit, close_trip, create_trip, delete_trip,
        list_trips, open_trip, redo_trip_edit, today_utc, undo_trip_edit,
    };

    /// A new trip is stored, edited while it is open and then deleted.
    #[tokio::test]
    async fn a_trip_is_created_edited_and_deleted() {
        let app = MockDesktopApp::new("commands-trip");
        let trip = create_trip(app.state(), "Poland".into(), today_utc()).unwrap();
        assert_eq!(list_trips(app.state()).unwrap()[0].trip_id, trip.id);
        let (channel, _events) = event_channel();
        open_trip(app.state(), trip.id, channel).await.unwrap();

        let edit = add_place("Warsaw", WARSAW);
        let outcome = apply_trip_edit(app.handle(), app.state(), trip.id, edit)
            .await
            .unwrap();
        close_trip(app.state(), trip.id);

        assert_eq!(outcome.trip.itinerary.trip_places().count(), 1);
        let closed = apply_trip_edit(
            app.handle(),
            app.state(),
            trip.id,
            TripEdit::RenameTrip("Baltic".into()),
        )
        .await;
        assert!(matches!(closed, Err(CommandError::TripNotOpen(id)) if id == trip.id));
        delete_trip(app.state(), trip.id).unwrap();
        assert!(list_trips(app.state()).unwrap().is_empty());
    }

    /// Undo takes back the last edit, and redo applies it again.
    #[tokio::test]
    async fn an_edit_is_undone_and_redone() {
        let app = MockDesktopApp::new("commands-undo");
        let trip = create_trip(app.state(), "Poland".into(), today_utc()).unwrap();
        let (channel, _events) = event_channel();
        open_trip(app.state(), trip.id, channel).await.unwrap();
        let edit = TripEdit::RenameTrip("Baltic".into());
        apply_trip_edit(app.handle(), app.state(), trip.id, edit)
            .await
            .unwrap();

        let undone = undo_trip_edit(app.handle(), app.state(), trip.id)
            .await
            .unwrap()
            .unwrap();
        let redone = redo_trip_edit(app.handle(), app.state(), trip.id)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(undone.trip.name, "Poland");
        assert_eq!(redone.trip.name, "Baltic");
    }

    /// A click on the map adds a place with a name from its coordinates.
    #[tokio::test]
    async fn a_place_added_on_the_map_has_a_provisional_name() {
        let app = MockDesktopApp::new("commands-map-click");
        // An empty cached answer keeps the reverse geocoding away from the network.
        app.state()
            .storage
            .store_place_search("reverse:en:52.229:21.003", &[])
            .unwrap();
        let trip = create_trip(app.state(), "Poland".into(), today_utc()).unwrap();
        let (channel, _events) = event_channel();
        open_trip(app.state(), trip.id, channel).await.unwrap();

        let outcome =
            add_place_at_coordinates(app.handle(), app.state(), trip.id, coordinates(WARSAW))
                .await
                .unwrap();

        let place = outcome.trip.itinerary.trip_places().next().unwrap();
        assert!(btt_backend::place_naming::has_provisional_name(place));
    }

    mod travellers {
        //! Traveller profiles.

        use crate::app_testing::MockDesktopApp;
        use crate::commands::{delete_traveller, list_travellers, save_traveller};

        /// A saved profile is listed until it is deleted.
        #[test]
        fn a_traveller_is_saved_listed_and_deleted() {
            let app = MockDesktopApp::without_timetable("commands-traveller");
            let traveller = btt_model::Traveller {
                id: btt_model::TravellerId::new_v7(),
                name: "Ada".into(),
                birth_date: chrono::NaiveDate::from_ymd_opt(1990, 5, 1).unwrap(),
                residence_country: "NL".into(),
                travel_class: btt_model::TravelClass::Second,
                discount_cards: Vec::new(),
                owned_pass: None,
                accompanying_traveller: None,
            };

            save_traveller(app.state(), traveller.clone()).unwrap();
            let saved = list_travellers(app.state()).unwrap();
            delete_traveller(app.state(), traveller.id).unwrap();

            assert_eq!(saved, [traveller]);
            assert!(list_travellers(app.state()).unwrap().is_empty());
        }
    }

    mod tickets {
        //! Tickets and passes for the journeys of a trip.

        use btt_model::{
            CommandError, EuroCents, LiveQuote, LiveQuoteRequest, PassScenarioLeg, TicketLeg,
            TravelClass, TripEdit, TripId, UnixTimeMinutes,
        };

        use crate::app_testing::{MockDesktopApp, PlannedTrip, plan_trip, store_booking_page};
        use crate::commands::{
            apply_trip_edit, fetch_live_quote, live_journey_price, plan_pass_scenarios,
            plan_tickets,
        };

        /// The tickets of a planned journey name the lookups for their live prices.
        ///
        /// A trip that has live prices turned off asks no booking site for them.
        #[tokio::test]
        async fn a_planned_journey_gets_tickets_that_can_be_priced_live() {
            let app = MockDesktopApp::new("commands-tickets");
            let PlannedTrip {
                trip,
                arrival_place_id,
                plan,
            } = plan_trip(&app).await;
            let leg = TicketLeg {
                arrival_place_id,
                journey: plan.chosen_journey.clone(),
                stations: plan.station_table.to_vec(),
            };

            let tickets = plan_tickets(app.state(), trip.id, vec![leg.clone()]).unwrap();
            let mut preferences = trip.preferences.clone();
            preferences.ticket_preferences.live_prices = false;
            let edit = TripEdit::SetTripPreferences(preferences);
            apply_trip_edit(app.handle(), app.state(), trip.id, edit)
                .await
                .unwrap();
            let journey_price = live_journey_price(app.state(), trip.id, leg).await.unwrap();

            assert!(
                tickets
                    .strategies
                    .iter()
                    .flat_map(|strategy| &strategy.items)
                    .any(|item| item.live_quote_request.is_some())
            );
            assert!(journey_price.is_none());
        }

        /// The live price of a booking page is converted to EUR.
        #[tokio::test]
        async fn a_live_quote_has_the_price_of_the_booking_page() {
            let app = MockDesktopApp::without_timetable("commands-live-quote");
            let link = "https://ebilet.intercity.pl/wyszukiwanie?time=10:00";
            // The page of the booking link costs 100 złoty, which is 25 euro.
            store_booking_page(&app, link, 100.0, "PLN");
            let request = LiveQuoteRequest {
                booking_link: link.into(),
                first_departure_time: UnixTimeMinutes(0),
                ride_count: 1,
                train_labels: Vec::new(),
                travel_class: TravelClass::Second,
                site_search: None,
                run: None,
                refresh: false,
                accommodation: None,
            };

            let quote = fetch_live_quote(app.state(), request).await.unwrap();

            let Some(LiveQuote::Priced(price)) = quote else {
                panic!("the page has a price, but the quote is {quote:?}");
            };
            assert_eq!(price.low, EuroCents(2500));
        }

        /// Without a pass option for a leg, the only scenario is single tickets.
        #[tokio::test]
        async fn legs_without_pass_options_need_single_tickets() {
            let app = MockDesktopApp::new("commands-scenarios");
            let PlannedTrip { trip, plan, .. } = plan_trip(&app).await;
            let leg = PassScenarioLeg {
                date: trip.start_date,
                single_cost_minutes: plan.best_journey_cost,
                single_price: Some(EuroCents(2500)),
                pass_options: Vec::new(),
            };

            let scenarios = plan_pass_scenarios(app.state(), trip.id, vec![leg]).unwrap();

            assert_eq!(scenarios.len(), 1);
            assert!(scenarios[0].pass.is_none());
        }

        /// Tickets are planned for open trips only.
        #[test]
        fn a_closed_trip_gets_no_tickets() {
            let app = MockDesktopApp::without_timetable("commands-closed-tickets");
            let trip_id = TripId::new_v7();

            let tickets = plan_tickets(app.state(), trip_id, Vec::new());
            let scenarios = plan_pass_scenarios(app.state(), trip_id, Vec::new());

            assert!(matches!(tickets, Err(CommandError::TripNotOpen(id)) if id == trip_id));
            assert!(matches!(scenarios, Err(CommandError::TripNotOpen(id)) if id == trip_id));
        }
    }

    mod places {
        //! The search for places by name.

        use btt_model::PlaceSearchResult;

        use crate::app_testing::{MockDesktopApp, WARSAW, coordinates};
        use crate::commands::{search_places, search_places_online};

        /// The local search finds a city without a network connection.
        #[tokio::test]
        async fn a_city_is_found_offline() {
            let app = MockDesktopApp::without_timetable("commands-search");

            let results = search_places(app.state(), "Warsaw".to_owned())
                .await
                .unwrap();

            assert_eq!(results[0].name, "Warsaw");
        }

        /// The online search returns the cached places that the local search does not find.
        #[tokio::test]
        async fn a_repeated_online_search_is_answered_from_the_cache() {
            let app = MockDesktopApp::without_timetable("commands-online-search");
            let village = PlaceSearchResult {
                name: "Qwertzuiop".into(),
                context: "Poland".into(),
                coordinates: coordinates(WARSAW),
            };
            app.state()
                .storage
                .store_place_search("search:en:qwertzuiop", std::slice::from_ref(&village))
                .unwrap();

            let results = search_places_online(app.state(), " Qwertzuiop ".to_owned())
                .await
                .unwrap();
            let empty = search_places_online(app.state(), "  ".to_owned())
                .await
                .unwrap();

            assert_eq!(results, [village]);
            assert!(empty.is_empty());
        }
    }

    /// Today in UTC follows the clock of the system.
    #[test]
    fn today_is_the_date_in_utc() {
        let before = chrono::Utc::now().date_naive();
        let today = today_utc();
        let after = chrono::Utc::now().date_naive();

        assert!(before <= today && today <= after);
    }
}
