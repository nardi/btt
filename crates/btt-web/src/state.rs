//! The state of the backend and the commands that read and change it.

use std::cell::{Cell, RefCell};
use std::sync::{Arc, Mutex, PoisonError};

use btt_backend::editing::{PreparedEdit, prepare_edit};
use btt_backend::place_naming::{has_provisional_name, provisional_place_name};
use btt_backend::pricing::PriceBookJourneyPricer;
use btt_backend::problem_report::{
    ProblemReportView, ReportSummary, TicketPlanRecord, TicketsReport, report_file_name,
    report_json, report_zip, reported_legs,
};
use btt_backend::sharing::{
    LinkOptions, share_snapshot, trip_file_json, trip_file_name, trip_of_file_json,
};
use btt_backend::tickets::{first_traveller, plan_trip_pass_scenarios, plan_trip_tickets};
use btt_backend::timetable_status::{
    InstalledBundle, OperatorEndDate, StatusInputs, build_status, installed_bundle_of,
};
use btt_fares::{FareData, PriceBook};
use btt_geo::TimeZoneFinder;
use btt_model::edit::NewTripPlace;
use btt_model::{
    CURRENT_TRIP_SCHEMA_VERSION, CommandError, GeoCoordinates, LegPlanningResult, PassScenarioLeg,
    PlaceInsertionPoint, PlanningSessionEvent, SnapshotLeg, StationSearchRadius, StoredTrip,
    TicketLeg, Traveller, TravellerId, Trip, TripEdit, TripEditNotices, TripEditOutcome,
    TripHistory, TripId, TripPlaceId, TripSnapshot, apply_edit,
};
use btt_planner::{
    DEFAULT_PLANNING_DEBOUNCE, LegCacheKey, LegPlanningBackend, LegResultStore, PlaceIndex,
    PlanningEventSink, TimetableBundleRouter, TripPlanningSession,
};
use btt_timetable::LoadedTimetableBundle;
use btt_timetable::manifest::TimetableManifest;
use chrono::{DateTime, FixedOffset, NaiveDate, Offset, Utc};
use futures_channel::mpsc::UnboundedSender;
use rustc_hash::FxHashMap;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use smol_str::SmolStr;

use crate::command::{Arguments, Failure};
use crate::host::{FileContents, Host, Outgoing};
use crate::storage::WebStorage;

/// Prefix of the text that stands for a channel in the arguments of a command.
const CHANNEL_PREFIX: &str = "__CHANNEL__:";

/// Version of the app that asks for timetables, which decides what bundles it can read.
const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Sends the planner's events to a channel of the page.
struct ChannelSink {
    /// The channel the page created for `open_trip`.
    channel_id: u32,
    /// The queue to the page.
    outbox: UnboundedSender<Outgoing>,
}

impl PlanningEventSink for ChannelSink {
    fn send_event(&self, event: PlanningSessionEvent) {
        if let Ok(json) = serde_json::to_string(&event) {
            // The queue only closes when the module shuts down, and then nobody needs the event.
            let _ = self.outbox.unbounded_send(Outgoing::Channel {
                channel_id: self.channel_id,
                json,
            });
        }
    }
}

/// A leg that the page read back from the browser's storage.
#[derive(Deserialize)]
struct StoredLeg {
    /// The cache key, in decimal.
    key: String,
    /// The planned leg as JSON.
    result: String,
}

/// Keeps planned legs in memory, and hands each new one to the page so it reaches the browser's
/// storage. The page reads the stored legs back in when the module starts.
#[derive(Clone)]
struct WebLegResultStore {
    /// The planned legs of the timetable in use.
    results: Arc<Mutex<FxHashMap<LegCacheKey, LegPlanningResult>>>,
    /// The queue to the page.
    outbox: UnboundedSender<Outgoing>,
}

impl WebLegResultStore {
    /// Creates a store with no legs that sends new legs to the page through a queue.
    fn new(outbox: UnboundedSender<Outgoing>) -> Self {
        Self {
            results: Arc::default(),
            outbox,
        }
    }

    /// Keeps a leg that the page stored earlier, without sending it back to the page.
    fn insert_stored(&self, key: LegCacheKey, result: LegPlanningResult) {
        self.results
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(key, result);
    }
}

impl LegResultStore for WebLegResultStore {
    fn load(&self, key: LegCacheKey) -> Option<LegPlanningResult> {
        self.results
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&key)
            .cloned()
    }

    fn store(&self, key: LegCacheKey, namespace: u64, result: &LegPlanningResult) {
        {
            let mut results = self.results.lock().unwrap_or_else(PoisonError::into_inner);
            // The cache key includes the bundle version, so results of an older bundle never
            // match. The limit only keeps memory in check.
            if results.len() >= 512 {
                results.clear();
            }
            results.insert(key, result.clone());
        }
        if let Ok(json) = serde_json::to_string(result) {
            // The queue only closes when the module shuts down, and then nobody needs the leg.
            let _ = self.outbox.unbounded_send(Outgoing::Leg {
                namespace: namespace.to_string(),
                key: key.0.to_string(),
                json,
            });
        }
    }
}

/// A trip the page has open, with the session that plans it.
struct OpenTrip {
    /// The current state of the trip, which every edit starts from.
    trip: Trip,
    /// Plans the trip and sends results to the page.
    planning_session: TripPlanningSession<ChannelSink, WebLegResultStore, PriceBookJourneyPricer>,
    /// Earlier and undone states of the trip.
    history: TripHistory,
}

/// The timetable the planner uses.
#[derive(Default)]
struct ActiveTimetable {
    /// Plans single legs. `None` until a bundle is installed.
    backend: Option<Arc<LegPlanningBackend<PriceBookJourneyPricer>>>,
    /// Facts about the bundle.
    installed: Option<InstalledBundle>,
}

/// What the page last learned about the timetables on the server.
#[derive(Default)]
struct ServerTimetables {
    /// The manifest, once a check succeeded.
    manifest: Option<TimetableManifest>,
    /// Why the last check failed.
    check_error: Option<String>,
}

/// Everything the commands share.
pub(crate) struct WebBackend {
    /// What the page and the module pass to each other.
    host: Host,
    /// The trips and travellers.
    storage: RefCell<WebStorage>,
    /// The pass list, reservation rules and price model.
    fare_data: Arc<FareData>,
    /// The sources that price single tickets.
    price_book: Arc<PriceBook>,
    /// Finds the time zone of places.
    time_zone_finder: Arc<TimeZoneFinder>,
    /// The timetable the planner uses.
    timetable: RefCell<ActiveTimetable>,
    /// The timetables on the server.
    server_timetables: RefCell<ServerTimetables>,
    /// Planned legs, shared by the sessions.
    leg_results: WebLegResultStore,
    /// The trips the page has open.
    open_trips: RefCell<FxHashMap<TripId, OpenTrip>>,
    /// The last ticket plan of each trip, for problem reports.
    ticket_plans: RefCell<FxHashMap<TripId, TicketPlanRecord>>,
    /// Whether the state changed since the page last saved it.
    state_changed: Cell<bool>,
}

/// Returns today's date in UTC.
fn today_utc() -> NaiveDate {
    let milliseconds = js_sys::Date::now();
    // The clock of a browser is a finite, positive number of milliseconds.
    #[allow(clippy::cast_possible_truncation)]
    let seconds = (milliseconds / 1000.0) as i64;
    chrono::DateTime::from_timestamp(seconds, 0)
        .map_or(NaiveDate::MIN, |moment| moment.date_naive())
}

/// Returns the time in milliseconds since the Unix epoch.
fn now_milliseconds() -> u64 {
    // The clock of a browser is a finite, positive number of milliseconds.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    {
        js_sys::Date::now() as u64
    }
}

/// Returns the time of the browser's clock in the browser's time zone.
fn now_local() -> DateTime<FixedOffset> {
    let date = js_sys::Date::new_0();
    // A time zone offset is a whole number of minutes, and the clock of a browser is a finite,
    // positive number of milliseconds.
    #[allow(clippy::cast_possible_truncation)]
    let (offset_seconds, seconds) = (
        -(date.get_timezone_offset() as i32) * 60,
        (date.get_time() / 1000.0) as i64,
    );
    let offset = FixedOffset::east_opt(offset_seconds).unwrap_or(Utc.fix());
    DateTime::from_timestamp(seconds, 0)
        .unwrap_or_default()
        .with_timezone(&offset)
}

/// Serializes the result of a command.
fn to_value(result: &impl Serialize) -> Result<Value, Failure> {
    serde_json::to_value(result).map_err(|error| Failure::Other(error.to_string()))
}

impl WebBackend {
    /// Creates the backend around the stored state of an earlier visit.
    pub(crate) fn new(host: Host, stored_state: Option<&str>) -> Result<Self, String> {
        let storage = match stored_state {
            Some(json) => WebStorage::from_json(json)?,
            None => WebStorage::default(),
        };
        // The data files are compiled in and a test in `btt-fares` loads them, so this cannot
        // fail.
        let fare_data = Arc::new(FareData::bundled().map_err(|error| error.to_string())?);
        let price_book = Arc::new(PriceBook::from_data(&fare_data));
        let leg_results = WebLegResultStore::new(host.outbox());
        Ok(Self {
            host,
            storage: RefCell::new(storage),
            fare_data,
            price_book,
            time_zone_finder: Arc::new(TimeZoneFinder::new()),
            timetable: RefCell::new(ActiveTimetable::default()),
            server_timetables: RefCell::new(ServerTimetables::default()),
            leg_results,
            open_trips: RefCell::new(FxHashMap::default()),
            ticket_plans: RefCell::new(FxHashMap::default()),
            state_changed: Cell::new(false),
        })
    }

    /// Loads a bundle and makes the planner use it. Trips that are open keep the bundle they
    /// opened with.
    pub(crate) fn install_bundle(&self, bytes: &[u8]) -> Result<(), String> {
        let loaded = LoadedTimetableBundle::from_bytes(bytes).map_err(|error| error.to_string())?;
        self.use_timetable(loaded);
        Ok(())
    }

    /// Makes the planner use a loaded bundle.
    fn use_timetable(&self, loaded: LoadedTimetableBundle) {
        let pricer =
            PriceBookJourneyPricer::new(Arc::clone(&self.fare_data), Arc::clone(&self.price_book));
        let router =
            TimetableBundleRouter::from_loaded(loaded, Arc::clone(&self.time_zone_finder), pricer);
        let installed = installed_bundle_of(&router);
        *self.timetable.borrow_mut() = ActiveTimetable {
            backend: Some(Arc::new(LegPlanningBackend::TimetableBundle(Arc::new(
                router,
            )))),
            installed: Some(installed),
        };
    }

    /// Records what the page learned from the server.
    pub(crate) fn record_manifest(
        &self,
        manifest_json: Option<&str>,
        check_error: Option<String>,
    ) -> Result<(), String> {
        let mut server = self.server_timetables.borrow_mut();
        if let Some(json) = manifest_json {
            server.manifest = Some(
                serde_json::from_str(json)
                    .map_err(|error| format!("the manifest is wrong: {error}"))?,
            );
        }
        server.check_error = check_error;
        Ok(())
    }

    /// Returns the namespace of the timetable in use, which keys the stored legs.
    pub(crate) fn leg_cache_namespace(&self) -> Result<String, String> {
        self.timetable
            .borrow()
            .backend
            .as_ref()
            .map(|backend| backend.cache_namespace().to_string())
            .ok_or_else(|| "the backend has no timetable".to_owned())
    }

    /// Keeps the planned legs that the page read back from the browser's storage. An entry that
    /// does not read back is skipped, because the planner plans it again when it is needed.
    pub(crate) fn load_leg_results(&self, entries_json: &str) -> Result<(), String> {
        let entries: Vec<StoredLeg> = serde_json::from_str(entries_json)
            .map_err(|error| format!("the stored legs are unreadable: {error}"))?;
        for entry in entries {
            let key = entry.key.parse().map(LegCacheKey);
            let result = serde_json::from_str::<LegPlanningResult>(&entry.result);
            if let (Ok(key), Ok(result)) = (key, result) {
                self.leg_results.insert_stored(key, result);
            } else {
                tracing::warn!("a stored leg does not read back");
            }
        }
        Ok(())
    }

    /// Runs one command.
    pub(crate) fn run(&self, command: &str, arguments: &Arguments) -> Result<Value, Failure> {
        let outcome = self.dispatch(command, arguments);
        if self.state_changed.replace(false) {
            self.host.save_state(&self.storage.borrow().to_json());
        }
        outcome
    }

    /// Finds the code of a command.
    fn dispatch(&self, command: &str, arguments: &Arguments) -> Result<Value, Failure> {
        match command {
            "list_trips" => to_value(&self.storage.borrow().list_trips()),
            "search_places" => {
                let query: String = arguments.get("query")?;
                to_value(&self.with_place_index(|index| index.search(&query)))
            }
            "create_trip" => self.create_trip(arguments.get("name")?, arguments.get("startDate")?),
            "import_trip_file" => self.import_trip_file(&arguments.get::<String>("contents")?),
            "open_trip" => {
                self.open_trip(arguments.get("tripId")?, channel_id(arguments, "events")?)
            }
            "close_trip" => {
                self.open_trips
                    .borrow_mut()
                    .remove(&arguments.get::<TripId>("tripId")?);
                Ok(Value::Null)
            }
            "apply_trip_edit" => {
                to_value(&self.apply_edit(arguments.get("tripId")?, arguments.get("edit")?)?)
            }
            "undo_trip_edit" => {
                to_value(&self.step_through_history(arguments.get("tripId")?, TripHistory::undo)?)
            }
            "redo_trip_edit" => {
                to_value(&self.step_through_history(arguments.get("tripId")?, TripHistory::redo)?)
            }
            "add_place_at_coordinates" => {
                let coordinates: GeoCoordinates = arguments.get("coordinates")?;
                let edit = TripEdit::AddPlace {
                    place: NewTripPlace {
                        name: provisional_place_name(coordinates),
                        coordinates,
                        station_search_radius: StationSearchRadius::DEFAULT,
                    },
                    insert_at: PlaceInsertionPoint::LeastAddedDistance,
                };
                to_value(&self.apply_edit(arguments.get("tripId")?, edit)?)
            }
            "web_name_place" => self.name_place(
                arguments.get("tripId")?,
                arguments.get("placeId")?,
                arguments.get("coordinates")?,
                arguments.get("name")?,
            ),
            "delete_trip" => {
                let trip_id: TripId = arguments.get("tripId")?;
                self.open_trips.borrow_mut().remove(&trip_id);
                self.storage.borrow_mut().delete_trip(trip_id);
                self.state_changed.set(true);
                Ok(Value::Null)
            }
            "list_travellers" => to_value(&self.storage.borrow().travellers()),
            "save_traveller" => {
                self.storage
                    .borrow_mut()
                    .save_traveller(&arguments.get::<Traveller>("traveller")?);
                self.state_changed.set(true);
                Ok(Value::Null)
            }
            "delete_traveller" => {
                self.storage
                    .borrow_mut()
                    .delete_traveller(arguments.get::<TravellerId>("travellerId")?);
                self.state_changed.set(true);
                Ok(Value::Null)
            }
            "plan_tickets" => self.plan_tickets(
                arguments.get("tripId")?,
                &arguments.get::<Vec<TicketLeg>>("legs")?,
            ),
            "plan_pass_scenarios" => self.plan_pass_scenarios(
                arguments.get("tripId")?,
                &arguments.get::<Vec<PassScenarioLeg>>("legs")?,
            ),
            // Booking sites do not allow requests from a page, so the browser has no live prices.
            "live_journey_price" | "fetch_live_quote" => Ok(Value::Null),
            "share_trip" => self.share_trip(arguments),
            "export_trip_file" => self.export_trip_file(
                arguments.get("tripId")?,
                &arguments.get::<Vec<SnapshotLeg>>("legs")?,
            ),
            "timetable_status" => Ok(to_value(&self.timetable_status())?),
            "operator_end_dates" => Ok(to_value(&self.operator_end_dates())?),
            "timetable_feeds" => Ok(to_value(&self.timetable_feeds())?),
            "set_timetable_checks" => {
                self.storage.borrow_mut().timetable_checks_enabled = arguments.get("enabled")?;
                self.state_changed.set(true);
                Ok(Value::Null)
            }
            other => Err(Failure::Other(format!(
                "the command `{other}` does not exist"
            ))),
        }
    }

    /// Runs a function on the index of the places that a local search finds. Without a
    /// timetable, the index has the cities only.
    pub(crate) fn with_place_index<T>(&self, function: impl FnOnce(&PlaceIndex) -> T) -> T {
        let backend = self.timetable.borrow().backend.clone();
        match backend.as_deref().and_then(LegPlanningBackend::place_index) {
            Some(index) => function(index),
            None => function(PlaceIndex::cities_only(&self.time_zone_finder)),
        }
    }

    /// Returns the backend that plans legs.
    fn planning_backend(
        &self,
    ) -> Result<Arc<LegPlanningBackend<PriceBookJourneyPricer>>, CommandError> {
        self.timetable
            .borrow()
            .backend
            .clone()
            .ok_or_else(|| CommandError::Timetable {
                message: "the app has no timetable, download one first".to_owned(),
            })
    }

    /// Checks that a start date lies in the days the timetable covers.
    fn check_start_date(&self, start_date: NaiveDate) -> Result<(), CommandError> {
        let window = self
            .timetable
            .borrow()
            .backend
            .as_ref()
            .and_then(|backend| backend.validity_window());
        match window {
            Some((first, last)) if start_date < first || start_date > last => {
                Err(CommandError::StartDateOutsideTimetable { first, last })
            }
            _ => Ok(()),
        }
    }

    /// Creates and stores an empty trip.
    fn create_trip(&self, name: SmolStr, start_date: NaiveDate) -> Result<Value, Failure> {
        self.check_start_date(start_date)?;
        let trip = Trip::new(name, start_date);
        self.save_trip(&trip);
        to_value(&trip)
    }

    /// Stores a trip.
    fn save_trip(&self, trip: &Trip) {
        self.storage
            .borrow_mut()
            .save_trip(trip, now_milliseconds());
        self.state_changed.set(true);
    }

    /// Opens a trip for editing and starts planning it.
    fn open_trip(&self, trip_id: TripId, channel_id: u32) -> Result<Value, Failure> {
        let trip = self
            .storage
            .borrow()
            .load_trip(trip_id)
            .ok_or(CommandError::TripNotFound(trip_id))?;
        let planning_session = TripPlanningSession::with_result_store(
            self.planning_backend()?,
            ChannelSink {
                channel_id,
                outbox: self.host.outbox(),
            },
            self.leg_results.clone(),
            DEFAULT_PLANNING_DEBOUNCE,
        );
        planning_session.trip_changed(trip.clone());
        self.open_trips.borrow_mut().insert(
            trip_id,
            OpenTrip {
                trip: trip.clone(),
                planning_session,
                history: TripHistory::default(),
            },
        );
        to_value(&trip)
    }

    /// Applies an edit from the page to an open trip, saves it and replans.
    fn apply_edit(&self, trip_id: TripId, edit: TripEdit) -> Result<TripEditOutcome, CommandError> {
        if let TripEdit::SetStartDate(start_date) = &edit {
            self.check_start_date(*start_date)?;
        }
        let mut open_trips = self.open_trips.borrow_mut();
        let open_trip = open_trips
            .get_mut(&trip_id)
            .ok_or(CommandError::TripNotOpen(trip_id))?;
        let PreparedEdit {
            trip,
            notices,
            description,
        } = prepare_edit(&open_trip.trip, edit)?;
        self.save_trip(&trip);
        let before = std::mem::replace(&mut open_trip.trip, trip.clone());
        open_trip.history.record(before, &trip, description);
        open_trip.planning_session.trip_changed(trip.clone());
        Ok(TripEditOutcome {
            trip,
            notices,
            history: open_trip.history.state(),
        })
    }

    /// Moves an open trip one step through its history, and saves and replans the trip it
    /// arrives at.
    fn step_through_history(
        &self,
        trip_id: TripId,
        step: impl FnOnce(&mut TripHistory, Trip) -> Option<Trip>,
    ) -> Result<Option<TripEditOutcome>, CommandError> {
        let mut open_trips = self.open_trips.borrow_mut();
        let open_trip = open_trips
            .get_mut(&trip_id)
            .ok_or(CommandError::TripNotOpen(trip_id))?;
        let Some(trip) = step(&mut open_trip.history, open_trip.trip.clone()) else {
            return Ok(None);
        };
        self.save_trip(&trip);
        open_trip.trip = trip.clone();
        open_trip.planning_session.trip_changed(trip.clone());
        Ok(Some(TripEditOutcome {
            trip,
            notices: TripEditNotices::default(),
            history: open_trip.history.state(),
        }))
    }

    /// Renames a place after the page looked up the town at its position. Does nothing when the
    /// traveller renamed or moved the place meanwhile.
    fn name_place(
        &self,
        trip_id: TripId,
        place_id: TripPlaceId,
        coordinates: GeoCoordinates,
        name: SmolStr,
    ) -> Result<Value, Failure> {
        let mut open_trips = self.open_trips.borrow_mut();
        let Some(open_trip) = open_trips.get_mut(&trip_id) else {
            return Ok(Value::Null);
        };
        let still_provisional = open_trip
            .trip
            .itinerary
            .place(place_id)
            .is_some_and(|place| place.coordinates == coordinates && has_provisional_name(place));
        if !still_provisional {
            return Ok(Value::Null);
        }
        let mut trip = open_trip.trip.clone();
        apply_edit(&mut trip, TripEdit::RenamePlace { place_id, name })
            .map_err(CommandError::InvalidEdit)?;
        self.save_trip(&trip);
        open_trip.trip = trip.clone();
        open_trip.planning_session.trip_changed_elsewhere(trip);
        Ok(Value::Null)
    }

    /// Returns the preferences of an open trip and the traveller its tickets are priced for.
    fn pricing_context(
        &self,
        trip_id: TripId,
    ) -> Result<(btt_model::TripPreferences, Option<Traveller>), CommandError> {
        let preferences = self
            .open_trips
            .borrow()
            .get(&trip_id)
            .map(|open_trip| open_trip.trip.preferences.clone())
            .ok_or(CommandError::TripNotOpen(trip_id))?;
        let storage = self.storage.borrow();
        let traveller = first_traveller(&preferences, storage.travellers()).cloned();
        Ok((preferences, traveller))
    }

    /// Finds the cheapest tickets for the journeys of a trip's legs, and keeps the plan for a
    /// problem report.
    fn plan_tickets(&self, trip_id: TripId, legs: &[TicketLeg]) -> Result<Value, Failure> {
        let (preferences, traveller) = self.pricing_context(trip_id)?;
        let plan = plan_trip_tickets(
            legs,
            &preferences,
            traveller.as_ref(),
            today_utc(),
            &self.fare_data,
            &self.price_book,
        );
        let value = to_value(&plan)?;
        self.ticket_plans.borrow_mut().insert(
            trip_id,
            TicketPlanRecord {
                created_at: now_local().to_rfc3339(),
                legs: legs.to_vec(),
                traveller,
                preferences: preferences.ticket_preferences,
                plan,
            },
        );
        Ok(value)
    }

    /// Makes a problem report for a trip and gives it to the page as a download. Returns the
    /// file name. The report has no log and no live price lookups, because the web app has
    /// neither.
    pub(crate) async fn export_problem_report(
        &self,
        arguments: &Arguments,
    ) -> Result<Value, Failure> {
        let trip_id: TripId = arguments.get("tripId")?;
        let note: String = arguments.get("note")?;
        let view: ProblemReportView = arguments.get("view")?;
        let trip = self.open_or_stored_trip(trip_id)?;
        let planning_backend = self.planning_backend()?;
        let now = now_local();
        let legs = reported_legs(&planning_backend, &trip, |cache_key| {
            Ok(self.leg_results.load(cache_key))
        })
        .await?;
        let summary = ReportSummary {
            note,
            created_at: now.to_rfc3339(),
            app_version: APP_VERSION,
            operating_system: "web",
            backend: planning_backend.kind_name(),
            timetable_version: Some(planning_backend.bundle_version())
                .filter(|version| *version != 0),
            bundle: None,
        };
        let tickets = TicketsReport::<()> {
            plan: self.ticket_plans.borrow().get(&trip_id).cloned(),
            live_quote_lookups: &[],
            price_model_observations: self.fare_data.price_model.read().observation_count(),
        };
        let stored_trip = StoredTrip {
            schema_version: CURRENT_TRIP_SCHEMA_VERSION,
            trip,
        };
        let files = [
            ("report.json", report_json(&summary)?),
            ("trip.json", report_json(&stored_trip)?),
            ("legs.json", report_json(&legs)?),
            ("view.json", report_json(&view)?),
            ("tickets.json", report_json(&tickets)?),
        ];
        let file_name = report_file_name(now);
        self.host
            .save_file(&file_name, FileContents::Zip(&report_zip(&files)?));
        Ok(json!(file_name))
    }

    /// Returns the trip as the page has it open, or else as it is stored.
    fn open_or_stored_trip(&self, trip_id: TripId) -> Result<Trip, CommandError> {
        if let Some(open_trip) = self.open_trips.borrow().get(&trip_id) {
            return Ok(open_trip.trip.clone());
        }
        self.storage
            .borrow()
            .load_trip(trip_id)
            .ok_or(CommandError::TripNotFound(trip_id))
    }

    /// Chooses how to cover a trip's legs with single tickets and passes.
    fn plan_pass_scenarios(
        &self,
        trip_id: TripId,
        legs: &[PassScenarioLeg],
    ) -> Result<Value, Failure> {
        let (preferences, traveller) = self.pricing_context(trip_id)?;
        to_value(&plan_trip_pass_scenarios(
            legs,
            &preferences,
            traveller.as_ref(),
            &self.fare_data,
        ))
    }

    /// Returns an open trip and its snapshot, from the legs as the page shows them.
    fn snapshot_of_open_trip(
        &self,
        trip_id: TripId,
        legs: &[SnapshotLeg],
    ) -> Result<(Trip, TripSnapshot), CommandError> {
        let trip = self
            .open_trips
            .borrow()
            .get(&trip_id)
            .map(|open_trip| open_trip.trip.clone())
            .ok_or(CommandError::TripNotOpen(trip_id))?;
        let snapshot = TripSnapshot::new(
            &trip,
            legs,
            today_utc(),
            self.planning_backend()?.bundle_version(),
        );
        Ok((trip, snapshot))
    }

    /// Writes an open trip as a link for the web viewer.
    fn share_trip(&self, arguments: &Arguments) -> Result<Value, Failure> {
        let (_, snapshot) = self.snapshot_of_open_trip(
            arguments.get("tripId")?,
            &arguments.get::<Vec<SnapshotLeg>>("legs")?,
        )?;
        let shared = share_snapshot(
            snapshot,
            LinkOptions {
                include_alternatives: arguments.get("includeAlternatives")?,
                include_prices: arguments.get("includePrices")?,
                name_places_by_station: arguments.get("namePlacesByStation")?,
                compact: arguments.get("compact")?,
            },
        )?;
        to_value(&shared)
    }

    /// Hands the page a trip file to download. Returns the name of the file.
    fn export_trip_file(&self, trip_id: TripId, legs: &[SnapshotLeg]) -> Result<Value, Failure> {
        let (trip, snapshot) = self.snapshot_of_open_trip(trip_id, legs)?;
        let file_name = trip_file_name(&snapshot.trip.name);
        let json = trip_file_json(snapshot, &trip)?;
        self.host.save_file(&file_name, FileContents::Json(&json));
        Ok(json!(file_name))
    }

    /// Stores the trip of a `.btt` file as a new trip. Returns the new trip.
    fn import_trip_file(&self, contents: &str) -> Result<Value, Failure> {
        let trip = trip_of_file_json(contents)?;
        self.save_trip(&trip);
        to_value(&trip)
    }

    /// Collects what the page shows about the timetable.
    fn timetable_status(&self) -> btt_backend::timetable_status::TimetableStatus {
        let server = self.server_timetables.borrow();
        build_status(
            self.timetable.borrow().installed.as_ref(),
            server.manifest.as_ref(),
            StatusInputs {
                today: today_utc(),
                app_version: APP_VERSION,
                checks_enabled: self.storage.borrow().timetable_checks_enabled,
                check_error: server.check_error.as_deref(),
            },
        )
    }

    /// Returns the listed operators whose trains stop before the timetable does.
    fn operator_end_dates(&self) -> Vec<OperatorEndDate> {
        self.timetable
            .borrow()
            .backend
            .as_ref()
            .map(|backend| {
                backend
                    .operator_ends()
                    .iter()
                    .map(|end| OperatorEndDate {
                        name: end.name.to_string(),
                        country: end.country.to_string(),
                        last_departure_date: end.last_departure_date,
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Returns the feeds of the timetable, ordered by name.
    fn timetable_feeds(&self) -> Vec<btt_backend::timetable_status::FeedCredit> {
        let mut feeds: Vec<_> = self
            .timetable
            .borrow()
            .backend
            .as_ref()
            .map(|backend| {
                backend
                    .feed_attributions()
                    .into_iter()
                    .map(
                        |(name, license, url)| btt_backend::timetable_status::FeedCredit {
                            name: name.to_owned(),
                            license: license.to_owned(),
                            url: url.to_owned(),
                        },
                    )
                    .collect()
            })
            .unwrap_or_default();
        feeds.sort_by(|left, right| left.name.cmp(&right.name));
        feeds
    }
}

/// Reads the number of the channel that an argument stands for, such as `__CHANNEL__:3`.
fn channel_id(arguments: &Arguments, name: &str) -> Result<u32, Failure> {
    let text: String = arguments.get(name)?;
    text.strip_prefix(CHANNEL_PREFIX)
        .and_then(|number| number.parse().ok())
        .ok_or_else(|| Failure::Other(format!("the argument `{name}` is not a channel")))
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the commands of the browser and for what they keep.
    //!
    //! The planned legs, the planning events and the channel arguments need no page. The
    //! commands need a `WebBackend`, which calls the functions of a page, so their tests are in
    //! a chapter that needs a JavaScript host.

    use btt_model::{LegPlanningResult, NoJourneyReason, PlanningRunId, PlanningSessionEvent};
    use btt_planner::{LegCacheKey, LegResultStore, PlanningEventSink};
    use futures_channel::mpsc::unbounded;

    use crate::command::Arguments;
    use crate::host::Outgoing;
    use crate::state;

    /// The result of a leg that no train can make.
    const NO_JOURNEY: LegPlanningResult =
        LegPlanningResult::NoJourneyFound(NoJourneyReason::TravelDateOutsideTimetable);

    /// The store keeps a planned leg and sends it to the page, which saves it in the storage of
    /// the browser under the namespace of the timetable.
    #[test]
    fn a_planned_leg_is_kept_and_sent_to_the_page() {
        let (outbox, mut inbox) = unbounded();
        let store = state::WebLegResultStore::new(outbox);

        store.store(LegCacheKey(42), 7, &NO_JOURNEY);

        assert_eq!(store.load(LegCacheKey(42)), Some(NO_JOURNEY));
        let Ok(Outgoing::Leg {
            namespace,
            key,
            json,
        }) = inbox.try_recv()
        else {
            panic!("The page must receive the planned leg.");
        };
        assert_eq!((namespace.as_str(), key.as_str()), ("7", "42"));
        assert_eq!(
            serde_json::from_str::<LegPlanningResult>(&json).unwrap(),
            NO_JOURNEY
        );
    }

    /// A leg that comes from the storage of the browser is not sent back to the page.
    #[test]
    fn a_stored_leg_is_not_sent_back() {
        let (outbox, mut inbox) = unbounded();
        let store = state::WebLegResultStore::new(outbox);

        store.insert_stored(LegCacheKey(42), NO_JOURNEY);

        assert_eq!(store.load(LegCacheKey(42)), Some(NO_JOURNEY));
        assert!(inbox.try_recv().is_err());
    }

    /// The events of a planning session go to the channel that the page opened the trip with.
    #[test]
    fn a_planning_event_goes_to_the_channel() {
        let (outbox, mut inbox) = unbounded();
        let sink = state::ChannelSink {
            channel_id: 3,
            outbox,
        };
        let event = PlanningSessionEvent::PlanningFinished {
            run_id: PlanningRunId(1),
        };

        sink.send_event(event.clone());

        let Ok(Outgoing::Channel { channel_id, json }) = inbox.try_recv() else {
            panic!("The page must receive the event.");
        };
        assert_eq!(channel_id, 3);
        assert_eq!(
            serde_json::from_str::<PlanningSessionEvent>(&json).unwrap(),
            event
        );
    }

    /// The page sends a channel as a text with the number of the channel.
    #[test]
    fn a_channel_argument_has_the_channel_number() {
        let arguments = Arguments::parse(r#"{"events": "__CHANNEL__:3"}"#).unwrap();

        assert!(state::channel_id(&arguments, "events").is_ok_and(|number| number == 3));
    }

    /// Cases that the page rarely or never creates.
    mod special_cases {
        use btt_planner::{LegCacheKey, LegResultStore};
        use futures_channel::mpsc::unbounded;

        use crate::command::{Arguments, Failure};
        use crate::state;
        use crate::state::tests::NO_JOURNEY;

        /// The store is emptied when it is full, so that it does not grow without limit.
        #[test]
        fn a_full_store_is_emptied() {
            let (outbox, _inbox) = unbounded();
            let store = state::WebLegResultStore::new(outbox);
            for key in 0..512 {
                store.store(LegCacheKey(key), 7, &NO_JOURNEY);
            }
            assert!(store.load(LegCacheKey(0)).is_some());

            store.store(LegCacheKey(512), 7, &NO_JOURNEY);

            assert_eq!(store.load(LegCacheKey(0)), None);
            assert!(store.load(LegCacheKey(512)).is_some());
        }

        /// A text without the channel prefix is not a channel.
        #[test]
        fn other_text_is_not_a_channel() {
            let arguments = Arguments::parse(r#"{"events": "3"}"#).unwrap();

            let Err(Failure::Other(message)) = state::channel_id(&arguments, "events") else {
                panic!("A text without the prefix must not be a channel.");
            };
            assert_eq!(message, "the argument `events` is not a channel");
        }
    }

    /// The commands on a backend that calls the functions of a page.
    #[cfg(target_arch = "wasm32")]
    mod in_a_page {
        use btt_backend::problem_report::ProblemReportView;
        use btt_model::edit::NewTripPlace;
        use btt_model::{
            CommandError, GeoCoordinates, LegPlanningResult, PassScenarioLeg, PlanningSessionEvent,
            SnapshotLeg, TicketLeg, Traveller, Trip, TripEdit, TripEditOutcome, TripId,
        };
        use btt_timetable::format::{BundleStationIndex, ServiceDayBitset};
        use btt_timetable::{
            BundleBuilder, FeedAttributionInput, LoadedTimetableBundle, StationInput,
            TrainLabelInput, TripInput, TripStopInput,
        };
        use chrono::NaiveDate;
        use serde_json::{Value, json};
        use wasm_bindgen_test::wasm_bindgen_test;

        use crate::command::{Arguments, Failure};
        use crate::page_testing::{FakePage, ReceivedCalls};
        use crate::state::WebBackend;

        /// The first day of the timetable.
        const FIRST_DAY: NaiveDate = NaiveDate::from_ymd_opt(2026, 7, 1).unwrap();

        /// Builds a timetable of 30 days, on which PKP Intercity trains run from Warsaw to
        /// Kraków every two hours.
        fn build_timetable() -> LoadedTimetableBundle {
            let mut builder = BundleBuilder::new(FIRST_DAY, 30, 2_026_070_101).unwrap();
            for (name, latitude, longitude) in [
                ("Warszawa Centralna", 52.228_8, 21.003_2),
                ("Kraków Główny", 50.067_2, 19.947_4),
            ] {
                builder
                    .add_station(StationInput {
                        name: name.into(),
                        coordinates: GeoCoordinates::from_degrees(latitude, longitude).unwrap(),
                        time_zone: "Europe/Warsaw".into(),
                        trainline_station_id: None,
                    })
                    .unwrap();
            }
            let mut every_day = ServiceDayBitset::default();
            for day in 0..30 {
                every_day.insert(day);
            }
            // The times are minutes after midnight.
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
            builder.add_attribution(FeedAttributionInput {
                feed_name: "pl_PKP".into(),
                license: "CC0-1.0".into(),
                url: "https://example.org/feed".into(),
            });
            LoadedTimetableBundle::from_bundle(&builder.build().unwrap()).unwrap()
        }

        /// Creates a backend on the functions of a page, with no stored state and no timetable.
        fn create_backend(page: &FakePage) -> WebBackend {
            WebBackend::new(page.create_host(), None).unwrap()
        }

        /// Runs a command that must succeed and returns its result.
        fn run(backend: &WebBackend, command: &str, arguments: &Value) -> Value {
            let arguments = Arguments::parse(&arguments.to_string()).unwrap();
            let Ok(result) = backend.run(command, &arguments) else {
                panic!("The command `{command}` must succeed.");
            };
            result
        }

        /// Runs a command that must fail with an error for the traveller, and returns the error.
        fn run_to_error(backend: &WebBackend, command: &str, arguments: &Value) -> CommandError {
            let arguments = Arguments::parse(&arguments.to_string()).unwrap();
            let Err(Failure::Command(error)) = backend.run(command, &arguments) else {
                panic!("The command `{command}` must fail with a command error.");
            };
            error
        }

        /// Returns the first planned leg that the page received, if any.
        fn find_planned_leg(received: &ReceivedCalls) -> Option<SnapshotLeg> {
            received.messages.iter().find_map(|(_, json)| {
                match serde_json::from_str(json).unwrap() {
                    PlanningSessionEvent::LegPlanned {
                        arrival_place_id,
                        result,
                        ..
                    } => Some(SnapshotLeg {
                        arrival_place_id,
                        result,
                    }),
                    _ => None,
                }
            })
        }

        /// A backend with an open trip from Warsaw to Kraków, whose leg is planned.
        struct PlannedTrip {
            /// The page of the backend.
            page: FakePage,
            /// The backend.
            backend: WebBackend,
            /// The trip after the two places were added.
            trip: Trip,
            /// The planned leg from Warsaw to Kraków.
            leg: SnapshotLeg,
        }

        /// Creates a trip on the first day of the timetable, opens it on channel 7, adds Warsaw
        /// and Kraków by their coordinates and waits for the plan of the leg.
        async fn plan_trip_to_krakow() -> PlannedTrip {
            let page = FakePage::new();
            let backend = create_backend(&page);
            backend.use_timetable(build_timetable());
            let created = run(
                &backend,
                "create_trip",
                &json!({"name": "Poland", "startDate": FIRST_DAY}),
            );
            let trip_id = created["id"].clone();
            run(
                &backend,
                "open_trip",
                &json!({"tripId": trip_id, "events": "__CHANNEL__:7"}),
            );
            let mut outcome = Value::Null;
            for (latitude, longitude) in [(52.23, 21.01), (50.06, 19.94)] {
                let coordinates = GeoCoordinates::from_degrees(latitude, longitude).unwrap();
                outcome = run(
                    &backend,
                    "add_place_at_coordinates",
                    &json!({"tripId": trip_id, "coordinates": coordinates}),
                );
            }
            let trip = serde_json::from_value::<TripEditOutcome>(outcome)
                .unwrap()
                .trip;
            page.wait_for(|received| {
                find_planned_leg(received).is_some() && !received.saved_legs.is_empty()
            })
            .await;
            let leg = find_planned_leg(&page.received()).unwrap();
            PlannedTrip {
                page,
                backend,
                trip,
                leg,
            }
        }

        /// The page receives the plan of an open trip on its channel and saves each planned leg.
        ///
        /// After a reload, the backend reads the saved leg back, so the planner does not have to
        /// plan the leg again.
        #[wasm_bindgen_test]
        async fn an_open_trip_is_planned() {
            let planned = plan_trip_to_krakow().await;

            assert!(matches!(planned.leg.result, LegPlanningResult::Found(_)));
            assert!(
                planned
                    .page
                    .received()
                    .messages
                    .iter()
                    .all(|(id, _)| *id == 7)
            );
            let (namespace, key, result) = planned.page.received().saved_legs[0].clone();
            assert_eq!(namespace, planned.backend.leg_cache_namespace().unwrap());

            let next_visit = create_backend(&FakePage::new());
            let entries = json!([{"key": key, "result": result}]).to_string();
            next_visit.load_leg_results(&entries).unwrap();
            let cache_key = btt_planner::LegCacheKey(key.parse().unwrap());
            assert!(
                btt_planner::LegResultStore::load(&next_visit.leg_results, cache_key).is_some()
            );
        }

        /// Edits of an open trip are saved, and undo and redo step through them.
        #[wasm_bindgen_test]
        async fn an_edit_can_be_undone() {
            let planned = plan_trip_to_krakow().await;
            let trip_id = planned.trip.id;
            let second_day = FIRST_DAY.succ_opt().unwrap();
            let edit = TripEdit::SetStartDate(second_day);

            let edited = run(
                &planned.backend,
                "apply_trip_edit",
                &json!({"tripId": trip_id, "edit": edit}),
            );
            let undone = run(
                &planned.backend,
                "undo_trip_edit",
                &json!({"tripId": trip_id}),
            );
            let redone = run(
                &planned.backend,
                "redo_trip_edit",
                &json!({"tripId": trip_id}),
            );

            assert_eq!(edited["trip"]["start_date"], json!(second_day));
            assert_eq!(undone["trip"]["start_date"], json!(FIRST_DAY));
            assert_eq!(redone["trip"]["start_date"], json!(second_day));
            let saved_state = planned.page.received().saved_states.last().unwrap().clone();
            assert!(saved_state.contains(&second_day.to_string()));
        }

        /// A place that the traveller added on the map gets the name of the town that the page
        /// looked up.
        #[wasm_bindgen_test]
        async fn a_place_gets_the_name_of_its_town() {
            let planned = plan_trip_to_krakow().await;
            let place = planned.trip.itinerary.trip_places().next().unwrap();
            let arguments = json!({
                "tripId": planned.trip.id,
                "placeId": place.id,
                "coordinates": place.coordinates,
                "name": "Warsaw",
            });

            run(&planned.backend, "web_name_place", &arguments);

            planned
                .page
                .wait_for(|received| {
                    received.messages.iter().any(|(_, json)| {
                        matches!(
                            serde_json::from_str(json),
                            Ok(PlanningSessionEvent::TripChanged(trip))
                                if trip.itinerary.place(place.id).unwrap().name == "Warsaw"
                        )
                    })
                })
                .await;
        }

        /// The planned journeys get single tickets and the choice between tickets and passes.
        #[wasm_bindgen_test]
        async fn a_planned_trip_gets_tickets() {
            let planned = plan_trip_to_krakow().await;
            let LegPlanningResult::Found(plan) = planned.leg.result else {
                panic!("The leg must have a journey.");
            };
            let ticket_leg = TicketLeg {
                arrival_place_id: planned.leg.arrival_place_id,
                journey: plan.chosen_journey.clone(),
                stations: plan.station_table.to_vec(),
            };
            let scenario_leg = PassScenarioLeg {
                date: FIRST_DAY,
                single_cost_minutes: plan.best_journey_cost,
                single_price: None,
                pass_options: Vec::new(),
            };

            let tickets = run(
                &planned.backend,
                "plan_tickets",
                &json!({"tripId": planned.trip.id, "legs": [ticket_leg]}),
            );
            let scenarios = run(
                &planned.backend,
                "plan_pass_scenarios",
                &json!({"tripId": planned.trip.id, "legs": [scenario_leg]}),
            );

            assert!(tickets.to_string().contains("PKP Intercity"));
            assert!(!scenarios.as_array().unwrap().is_empty());
        }

        /// An open trip becomes a link for the viewer and a file, and the file can be imported
        /// as a new trip.
        #[wasm_bindgen_test]
        async fn a_planned_trip_is_shared_and_exported() {
            let planned = plan_trip_to_krakow().await;
            let legs = [&planned.leg];

            let shared = run(
                &planned.backend,
                "share_trip",
                &json!({
                    "tripId": planned.trip.id,
                    "legs": legs,
                    "includeAlternatives": true,
                    "includePrices": true,
                    "namePlacesByStation": false,
                    "compact": false,
                }),
            );
            let file_name = run(
                &planned.backend,
                "export_trip_file",
                &json!({"tripId": planned.trip.id, "legs": legs}),
            );

            assert!(shared["url"].as_str().unwrap().contains('#'));
            let (name, contents) = planned.page.received().saved_files[0].clone();
            assert_eq!(json!(name), file_name);
            let imported = run(
                &planned.backend,
                "import_trip_file",
                &json!({"contents": contents.as_string().unwrap()}),
            );
            assert_eq!(imported["name"], "Poland");
            assert_ne!(imported["id"], json!(planned.trip.id));
        }

        /// A problem report is a ZIP archive that the page offers for download.
        #[wasm_bindgen_test]
        async fn a_problem_report_is_downloaded() {
            let planned = plan_trip_to_krakow().await;
            let view = ProblemReportView {
                selected_place_id: None,
                map_center: GeoCoordinates::from_degrees(52.0, 20.0).unwrap(),
                map_zoom: 6.0,
            };
            let arguments = json!({"tripId": planned.trip.id, "note": "Slow", "view": view});
            let arguments = Arguments::parse(&arguments.to_string()).unwrap();

            let Ok(file_name) = planned.backend.export_problem_report(&arguments).await else {
                panic!("The report must be made.");
            };

            let (name, contents) = planned.page.received().saved_files[0].clone();
            assert_eq!(json!(name), file_name);
            let bytes = js_sys::Uint8Array::new(&contents).to_vec();
            assert!(bytes.starts_with(b"PK"));
        }

        /// The timetable page of the app shows the installed bundle, its feeds and what the
        /// server has.
        #[wasm_bindgen_test]
        fn the_timetable_is_described() {
            let page = FakePage::new();
            let backend = create_backend(&page);
            backend.use_timetable(build_timetable());
            backend
                .record_manifest(Some(r#"{"bundles": []}"#), Some("offline".to_owned()))
                .unwrap();

            run(&backend, "set_timetable_checks", &json!({"enabled": false}));
            let status = run(&backend, "timetable_status", &json!({}));
            let feeds = run(&backend, "timetable_feeds", &json!({}));
            let ends = run(&backend, "operator_end_dates", &json!({}));

            assert_eq!(status["checks_enabled"], false);
            assert_eq!(status["check_error"], "offline");
            assert!(!status["installed"].is_null());
            assert_eq!(feeds[0]["name"], "pl_PKP");
            assert!(ends.as_array().unwrap().is_empty());
        }

        /// Trips and travellers can be listed, saved and deleted without a timetable, and every
        /// change gives the page a new state.
        #[wasm_bindgen_test]
        fn changes_are_saved_without_a_timetable() {
            let page = FakePage::new();
            let backend = create_backend(&page);
            let traveller = Traveller::new(
                "Ada".into(),
                NaiveDate::from_ymd_opt(1990, 3, 4).unwrap(),
                "NL".into(),
            );

            let trip = run(
                &backend,
                "create_trip",
                &json!({"name": "Spain", "startDate": "2027-05-01"}),
            );
            run(&backend, "save_traveller", &json!({"traveller": traveller}));
            let travellers = run(&backend, "list_travellers", &json!({}));
            run(
                &backend,
                "delete_traveller",
                &json!({"travellerId": traveller.id}),
            );
            run(&backend, "delete_trip", &json!({"tripId": trip["id"]}));

            assert_eq!(travellers, json!([traveller]));
            assert_eq!(run(&backend, "list_trips", &json!({})), json!([]));
            assert_eq!(page.received().saved_states.len(), 4);
        }

        /// Without a timetable, the search finds cities.
        #[wasm_bindgen_test]
        fn the_search_finds_cities() {
            let backend = create_backend(&FakePage::new());

            let results = run(&backend, "search_places", &json!({"query": "Warsaw"}));

            assert!(!results.as_array().unwrap().is_empty());
        }

        /// The browser has no live prices, because booking sites do not allow requests from a
        /// page.
        #[wasm_bindgen_test]
        fn there_are_no_live_prices() {
            let backend = create_backend(&FakePage::new());

            assert_eq!(run(&backend, "live_journey_price", &json!({})), Value::Null);
            assert_eq!(run(&backend, "fetch_live_quote", &json!({})), Value::Null);
        }

        /// A command reports what it needs and does not have.
        #[wasm_bindgen_test]
        fn commands_report_what_is_missing() {
            let page = FakePage::new();
            let backend = create_backend(&page);
            let trip = run(
                &backend,
                "create_trip",
                &json!({"name": "Poland", "startDate": FIRST_DAY}),
            );
            let trip_id: TripId = serde_json::from_value(trip["id"].clone()).unwrap();
            let open = json!({"tripId": trip_id, "events": "__CHANNEL__:1"});

            let error = run_to_error(&backend, "open_trip", &open);
            assert!(matches!(error, CommandError::Timetable { .. }));
            let edit = TripEdit::AddPlace {
                place: NewTripPlace {
                    name: "Kraków".into(),
                    coordinates: GeoCoordinates::from_degrees(50.06, 19.94).unwrap(),
                    station_search_radius: btt_model::StationSearchRadius::DEFAULT,
                },
                insert_at: btt_model::PlaceInsertionPoint::LeastAddedDistance,
            };
            let error = run_to_error(
                &backend,
                "apply_trip_edit",
                &json!({"tripId": trip_id, "edit": edit}),
            );
            assert!(matches!(error, CommandError::TripNotOpen(id) if id == trip_id));
            run(&backend, "close_trip", &json!({"tripId": trip_id}));

            backend.use_timetable(build_timetable());
            let error = run_to_error(
                &backend,
                "create_trip",
                &json!({"name": "Late", "startDate": "2027-05-01"}),
            );
            assert!(matches!(
                error,
                CommandError::StartDateOutsideTimetable { .. }
            ));
        }

        /// A stored leg that does not read back is skipped, because the planner can plan the
        /// leg again.
        #[wasm_bindgen_test]
        fn an_unreadable_stored_leg_is_skipped() {
            let backend = create_backend(&FakePage::new());
            let entries = json!([{"key": "not a number", "result": "{}"}]).to_string();

            assert_eq!(backend.load_leg_results(&entries), Ok(()));
            assert!(backend.leg_cache_namespace().is_err());
        }
    }
}
