//! Test support with an app on the mock runtime of Tauri and the shared state of the commands.
//!
//! The commands take a `State` and some of them an `AppHandle`, which only a Tauri app can pass.
//! The mock runtime passes both without a window system. The app of a test keeps its folders in a
//! temporary directory, plans on a small timetable and has its exchange rates in the database, so
//! it reads no files of the user and needs no network.

use std::path::{Path, PathBuf};
use std::time::Duration;

use btt_model::edit::NewTripPlace;
use btt_model::{
    GeoCoordinates, LegPlan, LegPlanningResult, PlaceInsertionPoint, PlanningSessionEvent,
    StationSearchRadius, Trip, TripEdit, TripPlaceId,
};
use btt_storage::Storage;
use btt_timetable::format::{BundleStationIndex, ServiceDayBitset};
use btt_timetable::{
    BundleBuilder, LoadedTimetableBundle, StationInput, TrainLabelInput, TripInput, TripStopInput,
};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::test::{MockRuntime, mock_builder, mock_context, noop_assets};
use tauri::utils::config::AppDirectoriesOverride;
use tauri::{App, AppHandle, Manager as _, State};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};

use crate::commands::{apply_trip_edit, create_trip, open_trip, today_utc};
use crate::log_buffer::RecentLogLines;
use crate::state::AppState;

/// Version of the timetable bundle of a test app.
pub(crate) const TIMETABLE_VERSION: u32 = 2_026_101_801;

/// Days that the timetable of a test app covers, from today on.
const TIMETABLE_DAYS: u16 = 60;

/// An address that refuses connections, in place of the address of the timetable manifest.
const UNREACHABLE_MANIFEST_URL: &str = "http://127.0.0.1:9/timetable.json";

/// Exchange rates in the form in which the exchange rate service keeps them.
const EXCHANGE_RATES: &str = r#"{"date":"2026-10-07","per_euro":{"PLN":4.0}}"#;

/// Coordinates of Warsaw Central, which the timetable of a test app serves.
pub(crate) const WARSAW: (f64, f64) = (52.2289, 21.0032);

/// Coordinates of Kraków Główny, which the timetable of a test app serves.
pub(crate) const KRAKOW: (f64, f64) = (50.0677, 19.9476);

/// Returns coordinates from degrees of latitude and longitude.
pub(crate) fn coordinates((latitude, longitude): (f64, f64)) -> GeoCoordinates {
    GeoCoordinates::from_degrees(latitude, longitude).expect("the coordinates are valid")
}

/// A new empty folder that is removed when it is dropped.
pub(crate) struct TemporaryDirectory(PathBuf);

impl TemporaryDirectory {
    /// Creates the folder. The name is unique to the test, so parallel tests share no files.
    pub(crate) fn new(test_name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("btt-app-{}-{test_name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("the temporary folder can be created");
        Self(path)
    }

    /// Returns the path of the folder.
    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TemporaryDirectory {
    fn drop(&mut self) {
        // A folder that stays behind does not affect the result of a test.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Writes a timetable bundle into the `bundles` folder of a data directory. PKP Intercity trains
/// run from Warsaw to Kraków every two hours from 06:00 UTC, every day from today on.
pub(crate) fn write_timetable(data_directory: &Path, version: u32) {
    let mut builder = BundleBuilder::new(today_utc(), TIMETABLE_DAYS, version)
        .expect("the validity window fits a bundle");
    for (name, position) in [("Warszawa Centralna", WARSAW), ("Kraków Główny", KRAKOW)] {
        builder
            .add_station(StationInput {
                name: name.into(),
                coordinates: coordinates(position),
                time_zone: "Europe/Warsaw".into(),
                trainline_station_id: None,
            })
            .expect("the station is valid");
    }
    let mut every_day = ServiceDayBitset::default();
    for day in 0..TIMETABLE_DAYS {
        every_day.insert(day);
    }
    for departure in (360..=1080).step_by(120) {
        let stop = |station, time| TripStopInput {
            station: BundleStationIndex(station),
            arrival: time,
            departure: time,
            boarding_allowed: true,
            alighting_allowed: true,
        };
        builder.add_trip(TripInput {
            stops: vec![stop(0, departure), stop(1, departure + 140)],
            service_days: every_day,
            train_label: TrainLabelInput {
                category: "IC".into(),
                number: departure.to_string(),
                agency: "PKP Intercity".into(),
                offers_berths: false,
            },
        });
    }
    let bundle = builder.build().expect("the bundle builds");
    let bundles_directory = data_directory.join("bundles");
    std::fs::create_dir_all(&bundles_directory).expect("the bundle folder can be created");
    let path = bundles_directory.join(crate::timetable_updates::bundle_file_name(version));
    LoadedTimetableBundle::write_bundle(&bundle, &path).expect("the bundle can be written");
}

/// A desktop app on the mock runtime, with `AppState` managed as `run` manages it.
pub(crate) struct MockDesktopApp {
    /// The app. It is declared before the folder, so it is dropped first.
    app: App<MockRuntime>,
    /// Holds the database, the bundles and the configuration of the app.
    directory: TemporaryDirectory,
}

impl MockDesktopApp {
    /// Creates an app that has a timetable.
    pub(crate) fn new(test_name: &str) -> Self {
        let directory = TemporaryDirectory::new(test_name);
        write_timetable(directory.path(), TIMETABLE_VERSION);
        Self::start(directory)
    }

    /// Creates an app that has no timetable yet, as after a first installation.
    pub(crate) fn without_timetable(test_name: &str) -> Self {
        Self::start(TemporaryDirectory::new(test_name))
    }

    /// Creates the app on a folder.
    fn start(directory: TemporaryDirectory) -> Self {
        let mut context = mock_context(noop_assets());
        // The folders that Tauri names for the app are all in the temporary directory.
        context.config_mut().app.app_directories_override =
            Some(AppDirectoriesOverride::Root(directory.path().to_path_buf()));
        let app = mock_builder().build(context).expect("the mock app builds");
        let storage =
            Storage::open(&directory.path().join("btt.sqlite3")).expect("the database opens");
        storage
            .store_quote("ecb:daily", EXCHANGE_RATES)
            .expect("the exchange rates can be saved");
        let mut state = AppState::new(
            app.handle().clone(),
            storage,
            directory.path(),
            RecentLogLines::default(),
        )
        .expect("the state can be created");
        state
            .timetable_updates
            .set_manifest_url(UNREACHABLE_MANIFEST_URL.to_owned());
        app.manage(state);
        Self { app, directory }
    }

    /// Returns the handle that Tauri passes to commands.
    pub(crate) fn handle(&self) -> AppHandle<MockRuntime> {
        self.app.handle().clone()
    }

    /// Returns the shared state, as Tauri passes it to commands.
    pub(crate) fn state(&self) -> State<'_, AppState> {
        self.app.state::<AppState>()
    }

    /// Returns the folder of the app.
    pub(crate) fn directory(&self) -> &Path {
        self.directory.path()
    }
}

/// Returns a channel for planning events and the receiver of the events that are sent on it.
pub(crate) fn event_channel() -> (
    Channel<PlanningSessionEvent>,
    UnboundedReceiver<PlanningSessionEvent>,
) {
    let (sender, receiver) = unbounded_channel();
    let channel = Channel::new(move |body| {
        if let InvokeResponseBody::Json(json) = body {
            // The receiver can be gone when a test has all the events that it needs.
            let _ = sender.send(serde_json::from_str(&json)?);
        }
        Ok(())
    });
    (channel, receiver)
}

/// Waits for the first planning event that `select` picks and returns what it makes of the event.
pub(crate) async fn wait_for_event<T>(
    events: &mut UnboundedReceiver<PlanningSessionEvent>,
    mut select: impl FnMut(PlanningSessionEvent) -> Option<T>,
) -> T {
    let search = async {
        loop {
            let event = events.recv().await.expect("the planning session is open");
            if let Some(selected) = select(event) {
                return selected;
            }
        }
    };
    tokio::time::timeout(Duration::from_mins(1), search)
        .await
        .expect("the event arrives within a minute")
}

/// Returns the edit that adds a named place where it adds the least distance to the itinerary.
pub(crate) fn add_place(name: &str, position: (f64, f64)) -> TripEdit {
    TripEdit::AddPlace {
        place: NewTripPlace {
            name: name.into(),
            coordinates: coordinates(position),
            station_search_radius: StationSearchRadius::DEFAULT,
        },
        insert_at: PlaceInsertionPoint::LeastAddedDistance,
    }
}

/// Saves what the booking page of a link shows, as after a lookup in the hidden window. The page
/// has one connection at the time of the search of the link.
pub(crate) fn store_booking_page(
    app: &MockDesktopApp,
    booking_link: &str,
    price: f64,
    currency: &str,
) {
    let departure =
        crate::booking_links::search_time(booking_link).expect("the booking link names a time");
    let cards = serde_json::json!([{
        "departure": departure,
        "arrival": null,
        "trains": [],
        "price": price,
        "currency": currency,
    }]);
    app.state()
        .storage
        .store_quote(&format!("page:{booking_link}"), &cards.to_string())
        .expect("the page can be saved");
}

/// An open trip from Warsaw to Kraków with its planned leg.
pub(crate) struct PlannedTrip {
    /// The trip, with both places.
    pub(crate) trip: Trip,
    /// The place at which the leg arrives.
    pub(crate) arrival_place_id: TripPlaceId,
    /// The journeys of the leg.
    pub(crate) plan: Box<LegPlan>,
}

/// Creates a trip that starts in a week, opens it, adds Warsaw and Kraków and waits for the plan
/// of the leg between them.
pub(crate) async fn plan_trip(app: &MockDesktopApp) -> PlannedTrip {
    let start_date = today_utc() + chrono::Days::new(7);
    let trip = create_trip(app.state(), "Poland".into(), start_date).expect("the trip is created");
    let (channel, mut events) = event_channel();
    open_trip(app.state(), trip.id, channel)
        .await
        .expect("the trip opens");
    let mut trip = trip;
    for (name, position) in [("Warsaw", WARSAW), ("Kraków", KRAKOW)] {
        let edit = add_place(name, position);
        trip = apply_trip_edit(app.handle(), app.state(), trip.id, edit)
            .await
            .expect("the place is added")
            .trip;
    }
    let (arrival_place_id, result) = wait_for_event(&mut events, |event| match event {
        PlanningSessionEvent::LegPlanned {
            arrival_place_id,
            result,
            ..
        } => Some((arrival_place_id, result)),
        _ => None,
    })
    .await;
    let LegPlanningResult::Found(plan) = result else {
        panic!("the leg has a journey, but the planner found {result:?}");
    };
    PlannedTrip {
        trip,
        arrival_place_id,
        plan,
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations of the app that the tests of the commands run on.

    use crate::app_testing::{
        KRAKOW, MockDesktopApp, PlannedTrip, TIMETABLE_VERSION, TemporaryDirectory, WARSAW,
        add_place, coordinates, event_channel, plan_trip, store_booking_page, wait_for_event,
        write_timetable,
    };

    /// A test app plans a leg on its timetable and keeps its files in its own folder.
    #[tokio::test]
    async fn a_test_app_plans_a_leg_on_its_own_timetable() {
        let app = MockDesktopApp::new("app-testing-plan");

        let PlannedTrip {
            trip,
            arrival_place_id,
            plan,
        } = plan_trip(&app).await;

        let last_place = trip
            .itinerary
            .trip_places()
            .last()
            .expect("the trip has places");
        assert_eq!(last_place.id, arrival_place_id);
        assert_eq!(last_place.coordinates, coordinates(KRAKOW));
        assert!(!plan.station_table.is_empty());
        assert_eq!(
            app.state().installed_bundle().map(|bundle| bundle.version),
            Some(TIMETABLE_VERSION)
        );
        assert!(app.directory().join("btt.sqlite3").is_file());
    }

    /// An app without a timetable starts with no planning backend until a bundle is written.
    #[test]
    fn an_app_without_a_timetable_has_no_planning_backend() {
        let app = MockDesktopApp::without_timetable("app-testing-empty");

        assert!(app.state().planning_backend().is_err());

        let directory = TemporaryDirectory::new("app-testing-bundle");
        write_timetable(directory.path(), TIMETABLE_VERSION);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    /// An event channel passes on the events that the app sends to the frontend.
    #[tokio::test]
    async fn an_event_channel_receives_the_events_of_a_planning_session() {
        let app = MockDesktopApp::new("app-testing-events");
        let (channel, mut events) = event_channel();
        let trip = btt_model::Trip::new("Poland".into(), chrono::Local::now().date_naive());
        app.state()
            .open_trip(trip.clone(), channel)
            .expect("the trip opens");

        app.state()
            .apply_edit_from_frontend(trip.id, add_place("Warsaw", WARSAW))
            .expect("the place is added");

        wait_for_event(&mut events, |event| {
            matches!(
                event,
                btt_model::PlanningSessionEvent::PlanningStarted { .. }
            )
            .then_some(())
        })
        .await;
    }

    /// A stored booking page answers the lookup of its link without a window.
    #[tokio::test]
    async fn a_stored_booking_page_is_found_by_its_link() {
        let app = MockDesktopApp::without_timetable("app-testing-page");
        let link = "https://ebilet.intercity.pl/wyszukiwanie?time=10:00";

        store_booking_page(&app, link, 100.0, "PLN");

        let state = app.state();
        let service = state.webview_service.as_ref().unwrap();
        let cards = service.cards(link).await.unwrap();
        assert_eq!(cards[0].departure, "10:00");
    }
}
