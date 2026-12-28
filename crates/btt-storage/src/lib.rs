//! SQLite storage for trips, settings and caches.
//!
//! Trips are stored as JSON documents, because the `.btt` export uses the same document and
//! JSON migrations can edit old documents without old type definitions. Caches use `postcard`,
//! because only BTT reads them and a format change only needs a cache flush.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

use btt_model::{
    EuroCents, FareKind, ForeignAmount, LegPlanningResult, PlaceSearchResult, PriceObservation,
    RunDescription, Traveller, Trip, TripDocumentError, TripId, TripSummary, trip_from_document,
    trip_to_document,
};
use btt_sync::{
    Blob, CopyId, SavedHead, SavedTrip, SessionChange, SlotId, SpaceId, StorageChange,
    SynchronizationSettings,
};
use chrono::NaiveDate;
use rusqlite::{Connection, OptionalExtension, params};
use rusqlite_migration::{M, Migrations};
use thiserror::Error;
use uuid::Uuid;

/// Seconds a cached place search stays valid. Place names and positions rarely change.
const PLACE_SEARCH_CACHE_LIFETIME_SECONDS: i64 = 30 * 24 * 60 * 60;

/// Schema migrations in order. `rusqlite_migration` records the applied count in SQLite's
/// `user_version`.
const SCHEMA_MIGRATIONS: &[M<'static>] = &[
    M::up(
        "CREATE TABLE trips (
        trip_id BLOB PRIMARY KEY NOT NULL,
        name TEXT NOT NULL,
        start_date TEXT NOT NULL,
        place_count INTEGER NOT NULL,
        updated_at INTEGER NOT NULL,
        document TEXT NOT NULL
    ) STRICT;
    CREATE TABLE settings (
        setting_key TEXT PRIMARY KEY NOT NULL,
        setting_value TEXT NOT NULL
    ) STRICT;
    CREATE TABLE geocode_cache (
        request_key TEXT PRIMARY KEY NOT NULL,
        fetched_at INTEGER NOT NULL,
        search_results BLOB NOT NULL
    ) STRICT;",
    ),
    // Planned legs by the cache key of their input. The namespace names the backend and
    // timetable bundle version, so results of an old bundle can be deleted in one statement.
    M::up(
        "CREATE TABLE leg_cache (
        leg_cache_key INTEGER PRIMARY KEY NOT NULL,
        cache_namespace INTEGER NOT NULL,
        leg_result BLOB NOT NULL
    ) STRICT;",
    ),
    // Traveller profiles as JSON documents, like trips. They belong to the app and not to a trip.
    M::up(
        "CREATE TABLE travellers (
        traveller_id BLOB PRIMARY KEY NOT NULL,
        position INTEGER NOT NULL,
        document TEXT NOT NULL
    ) STRICT;",
    ),
    // Documents fetched from booking sites, by key, with the time they were fetched.
    M::up(
        "CREATE TABLE quote_cache (
        cache_key TEXT PRIMARY KEY NOT NULL,
        fetched_at INTEGER NOT NULL,
        document TEXT NOT NULL
    ) STRICT;",
    ),
    // Live prices of tickets, which the price model learns from. Each row holds the facts of
    // the lookup and nothing derived, so a change of the model can read old rows anew. The
    // rides are a JSON array. One route keeps at most one price per departure and lookup day.
    M::up(
        "CREATE TABLE price_observations (
        observation_id INTEGER PRIMARY KEY,
        from_station TEXT NOT NULL,
        to_station TEXT NOT NULL,
        local_departure TEXT NOT NULL,
        looked_up_on TEXT NOT NULL,
        price_cents INTEGER NOT NULL,
        original_hundredths INTEGER,
        original_currency TEXT,
        source TEXT NOT NULL,
        rides TEXT NOT NULL,
        UNIQUE (from_station, to_station, local_departure, looked_up_on)
    ) STRICT;",
    ),
    // The heads of synchronized objects as encrypted versions. `btt_sync::Session` decrypts them.
    M::up(
        "CREATE TABLE heads (
        space BLOB NOT NULL,
        slot INTEGER NOT NULL,
        copy BLOB NOT NULL,
        blob BLOB NOT NULL,
        PRIMARY KEY (space, slot)
    ) STRICT;",
    ),
    // The kind of fare of a live price, as `FareKind::text` names it. Rows saved before the
    // column existed are `unknown`.
    M::up("ALTER TABLE price_observations ADD COLUMN fare_kind TEXT NOT NULL DEFAULT 'unknown';"),
];

/// Setting that contains the [`SynchronizationSettings`] as JSON.
const SYNCHRONIZATION_SETTING: &str = "synchronization";

/// Errors from reading or writing storage.
#[derive(Debug, Error)]
pub enum StorageError {
    /// SQLite reported an error.
    #[error("database error: {0}")]
    Database(#[from] rusqlite::Error),
    /// The schema could not be brought to the current version.
    #[error("database migration failed: {0}")]
    Migration(#[from] rusqlite_migration::Error),
    /// A trip document could not be read or written.
    #[error(transparent)]
    TripDocument(#[from] TripDocumentError),
    /// A traveller document could not be read or written.
    #[error("invalid traveller document: {0}")]
    TravellerDocument(#[from] serde_json::Error),
    /// A cache entry could not be read or written.
    #[error("invalid cache entry: {0}")]
    CacheEntry(#[from] postcard::Error),
    /// The synchronization settings could not be read or written.
    #[error("invalid synchronization settings: {0}")]
    SynchronizationSettings(serde_json::Error),
    /// The rides of a live price could not be read or written.
    #[error("invalid rides of a live price: {0}")]
    ObservationRides(serde_json::Error),
}

impl From<StorageError> for btt_model::CommandError {
    fn from(error: StorageError) -> Self {
        Self::Storage {
            message: error.to_string(),
        }
    }
}

/// The app's SQLite database. One connection behind a mutex, because the app has one writer.
pub struct Storage {
    /// The open connection.
    connection: Mutex<Connection>,
}

impl Storage {
    /// Opens or creates the database file and brings its schema up to date.
    ///
    /// # Errors
    ///
    /// Returns an error when the file cannot be opened or a migration fails.
    pub fn open(path: &Path) -> Result<Self, StorageError> {
        let connection = Connection::open(path)?;
        // WAL mode makes the small write after every edit cheap.
        connection.pragma_update(None, "journal_mode", "WAL")?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        Self::from_connection(connection)
    }

    /// Creates a database in memory, for tests.
    ///
    /// # Errors
    ///
    /// Returns an error when a migration fails.
    pub fn open_in_memory() -> Result<Self, StorageError> {
        Self::from_connection(Connection::open_in_memory()?)
    }

    /// Migrates a connection and wraps it.
    fn from_connection(mut connection: Connection) -> Result<Self, StorageError> {
        Migrations::from_slice(SCHEMA_MIGRATIONS).to_latest(&mut connection)?;
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    /// Locks the connection. A panic in another holder cannot leave SQLite in a half-written
    /// state, so a poisoned lock is used as is.
    fn connection(&self) -> MutexGuard<'_, Connection> {
        self.connection
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Returns a summary of every trip, most recently changed first.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn list_trips(&self) -> Result<Vec<TripSummary>, StorageError> {
        let connection = self.connection();
        let mut statement = connection.prepare_cached(
            "SELECT trip_id, name, start_date, place_count, document FROM trips
                ORDER BY updated_at DESC",
        )?;
        let summaries = statement
            .query_map([], |row| {
                let document: String = row.get(4)?;
                Ok(TripSummary {
                    trip_id: TripId(Uuid::from_bytes(row.get(0)?)),
                    name: row.get::<_, String>(1)?.into(),
                    start_date: row.get::<_, NaiveDate>(2)?,
                    place_count: row.get(3)?,
                    // A document that cannot be read costs the trip its map and not its place in
                    // the list.
                    route: trip_from_document(&document)
                        .map(|trip| trip.summary_route())
                        .unwrap_or_default(),
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(summaries)
    }

    /// Loads a trip, upgrading its document if it comes from an older schema version.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or the document cannot be read.
    pub fn load_trip(&self, trip_id: TripId) -> Result<Option<Trip>, StorageError> {
        let document: Option<String> = self
            .connection()
            .prepare_cached("SELECT document FROM trips WHERE trip_id = ?1")?
            .query_row([trip_id.0.as_bytes()], |row| row.get(0))
            .optional()?;
        Ok(document.as_deref().map(trip_from_document).transpose()?)
    }

    /// Returns every trip whose document can be read, with the time of its last change.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn list_saved_trips(&self) -> Result<Vec<SavedTrip>, StorageError> {
        let connection = self.connection();
        let mut statement = connection.prepare_cached("SELECT document, updated_at FROM trips")?;
        let rows = statement
            .query_map([], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows
            .into_iter()
            .filter_map(|(document, updated_at)| {
                Some(SavedTrip {
                    trip: trip_from_document(&document).ok()?,
                    edited_at: u64::try_from(updated_at).unwrap_or(0),
                })
            })
            .collect())
    }

    /// Returns the settings of the synchronization.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or the settings cannot be read.
    pub fn synchronization_settings(&self) -> Result<SynchronizationSettings, StorageError> {
        self.setting(SYNCHRONIZATION_SETTING)?.map_or(
            Ok(SynchronizationSettings::default()),
            |settings| {
                serde_json::from_str(&settings).map_err(StorageError::SynchronizationSettings)
            },
        )
    }

    /// Returns the heads of all synchronized objects.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn list_heads(&self) -> Result<Vec<SavedHead>, StorageError> {
        let connection = self.connection();
        let mut statement =
            connection.prepare_cached("SELECT space, slot, copy, blob FROM heads")?;
        Ok(statement
            .query_map([], |row| {
                Ok(SavedHead {
                    space: SpaceId(row.get(0)?),
                    slot: SlotId(row.get::<_, i64>(1)?.cast_unsigned()),
                    copy: CopyId(row.get(2)?),
                    blob: Blob(row.get(3)?),
                })
            })?
            .collect::<Result<_, _>>()?)
    }

    /// Saves everything in a change of the synchronization session, or nothing when it fails.
    ///
    /// All changes of trips and travellers use this function, also without synchronization.
    ///
    /// # Errors
    ///
    /// Returns an error when a document cannot be written or a query fails.
    pub fn apply_change(&self, change: &SessionChange) -> Result<(), StorageError> {
        let mut connection = self.connection();
        let transaction = connection.transaction()?;
        if let Some(settings) = &change.settings {
            let settings =
                serde_json::to_string(settings).map_err(StorageError::SynchronizationSettings)?;
            write_setting(&transaction, SYNCHRONIZATION_SETTING, &settings)?;
        }
        for storage_change in &change.heads {
            write_head(&transaction, storage_change)?;
        }
        for space in &change.closed_spaces {
            transaction
                .prepare_cached("DELETE FROM heads WHERE space = ?1")?
                .execute([&space.0])?;
        }
        for saved in &change.saved_trips {
            write_trip(&transaction, saved)?;
        }
        for trip_id in &change.removed_trips {
            transaction
                .prepare_cached("DELETE FROM trips WHERE trip_id = ?1")?
                .execute([trip_id.0.as_bytes()])?;
        }
        for traveller in &change.saved_travellers {
            write_traveller(&transaction, traveller)?;
        }
        for traveller_id in &change.removed_travellers {
            transaction
                .prepare_cached("DELETE FROM travellers WHERE traveller_id = ?1")?
                .execute([traveller_id.0.as_bytes()])?;
        }
        Ok(transaction.commit()?)
    }

    /// Returns every traveller profile in the order they were first saved.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a document cannot be read.
    pub fn list_travellers(&self) -> Result<Vec<Traveller>, StorageError> {
        let connection = self.connection();
        let mut statement =
            connection.prepare_cached("SELECT document FROM travellers ORDER BY position")?;
        let documents = statement
            .query_map([], |row| row.get::<_, String>(0))?
            .collect::<Result<Vec<_>, _>>()?;
        documents
            .iter()
            .map(|document| Ok(serde_json::from_str(document)?))
            .collect()
    }

    /// Returns the value of a setting, or `None` when it was never saved.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn setting(&self, setting_key: &str) -> Result<Option<String>, StorageError> {
        Ok(self
            .connection()
            .prepare_cached("SELECT setting_value FROM settings WHERE setting_key = ?1")?
            .query_row(params![setting_key], |row| row.get(0))
            .optional()?)
    }

    /// Saves the value of a setting, replacing an earlier one.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn set_setting(&self, setting_key: &str, setting_value: &str) -> Result<(), StorageError> {
        Ok(write_setting(
            &self.connection(),
            setting_key,
            setting_value,
        )?)
    }

    /// Returns a document fetched from a booking site, if it was saved at most `max_age_seconds`
    /// ago.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn cached_quote(
        &self,
        cache_key: &str,
        max_age_seconds: i64,
    ) -> Result<Option<String>, StorageError> {
        let oldest = unix_seconds_now() - max_age_seconds;
        Ok(self
            .connection()
            .prepare_cached(
                "SELECT document FROM quote_cache WHERE cache_key = ?1 AND fetched_at >= ?2",
            )?
            .query_row(params![cache_key, oldest], |row| row.get(0))
            .optional()?)
    }

    /// Saves a document fetched from a booking site, replacing an earlier one.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn store_quote(&self, cache_key: &str, document: &str) -> Result<(), StorageError> {
        self.connection()
            .prepare_cached(
                "INSERT OR REPLACE INTO quote_cache (cache_key, fetched_at, document)
                 VALUES (?1, ?2, ?3)",
            )?
            .execute(params![cache_key, unix_seconds_now(), document])?;
        Ok(())
    }

    /// Returns the cached results of a place search, if they exist and have not expired.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or the entry cannot be decoded.
    pub fn cached_place_search(
        &self,
        request_key: &str,
    ) -> Result<Option<Vec<PlaceSearchResult>>, StorageError> {
        let encoded: Option<Vec<u8>> = self
            .connection()
            .prepare_cached(
                "SELECT search_results FROM geocode_cache
                 WHERE request_key = ?1 AND fetched_at > ?2",
            )?
            .query_row(
                params![
                    request_key,
                    unix_seconds_now() - PLACE_SEARCH_CACHE_LIFETIME_SECONDS
                ],
                |row| row.get(0),
            )
            .optional()?;
        Ok(encoded.as_deref().map(postcard::from_bytes).transpose()?)
    }

    /// Stores the results of a place search.
    ///
    /// # Errors
    ///
    /// Returns an error when the entry cannot be encoded or the query fails.
    pub fn store_place_search(
        &self,
        request_key: &str,
        search_results: &[PlaceSearchResult],
    ) -> Result<(), StorageError> {
        let encoded = postcard::to_stdvec(search_results)?;
        self.connection()
            .prepare_cached(
                "INSERT OR REPLACE INTO geocode_cache (request_key, fetched_at, search_results)
                 VALUES (?1, ?2, ?3)",
            )?
            .execute(params![request_key, unix_seconds_now(), encoded])?;
        Ok(())
    }

    /// Returns a planned leg by its cache key, if one is stored.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or the entry cannot be decoded.
    pub fn cached_leg_result(
        &self,
        leg_cache_key: u64,
    ) -> Result<Option<LegPlanningResult>, StorageError> {
        let encoded: Option<Vec<u8>> = self
            .connection()
            .prepare_cached("SELECT leg_result FROM leg_cache WHERE leg_cache_key = ?1")?
            .query_row([sqlite_integer(leg_cache_key)], |row| row.get(0))
            .optional()?;
        Ok(encoded.as_deref().map(postcard::from_bytes).transpose()?)
    }

    /// Stores a planned leg under its cache key and the namespace of the backend that planned
    /// it.
    ///
    /// # Errors
    ///
    /// Returns an error when the entry cannot be encoded or the query fails.
    pub fn store_leg_result(
        &self,
        leg_cache_key: u64,
        cache_namespace: u64,
        result: &LegPlanningResult,
    ) -> Result<(), StorageError> {
        let encoded = postcard::to_stdvec(result)?;
        self.connection()
            .prepare_cached(
                "INSERT OR REPLACE INTO leg_cache (leg_cache_key, cache_namespace, leg_result)
                 VALUES (?1, ?2, ?3)",
            )?
            .execute(params![
                sqlite_integer(leg_cache_key),
                sqlite_integer(cache_namespace),
                encoded
            ])?;
        Ok(())
    }

    /// Deletes planned legs of every other namespace, such as those of an older timetable
    /// bundle. Returns how many it deleted.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn delete_leg_results_outside(&self, cache_namespace: u64) -> Result<usize, StorageError> {
        Ok(self
            .connection()
            .prepare_cached("DELETE FROM leg_cache WHERE cache_namespace <> ?1")?
            .execute([sqlite_integer(cache_namespace)])?)
    }

    /// Saves a live price for the price model. Returns `false` and keeps the earlier row when
    /// the route already has a price for the same departure from the same day of lookup.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn store_price_observation(
        &self,
        observation: &PriceObservation,
    ) -> Result<bool, StorageError> {
        let run = &observation.run;
        let rides = serde_json::to_string(&run.rides).map_err(StorageError::ObservationRides)?;
        let inserted = self
            .connection()
            .prepare_cached(
                "INSERT OR IGNORE INTO price_observations (from_station, to_station,
                 local_departure, looked_up_on, price_cents, original_hundredths,
                 original_currency, source, rides, fare_kind)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            )?
            .execute(params![
                run.from_station.as_str(),
                run.to_station.as_str(),
                run.local_departure,
                observation.looked_up_on,
                observation.price.0,
                observation
                    .original
                    .as_ref()
                    .map(|amount| amount.hundredths),
                observation
                    .original
                    .as_ref()
                    .map(|amount| amount.currency.as_str()),
                observation.source.as_str(),
                rides,
                observation.fare_kind.text(),
            ])?;
        Ok(inserted > 0)
    }

    /// Returns the saved live prices in the order of their lookup.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails or a row holds rides that do not decode.
    pub fn list_price_observations(&self) -> Result<Vec<PriceObservation>, StorageError> {
        let connection = self.connection();
        let mut statement = connection.prepare_cached(
            "SELECT from_station, to_station, local_departure, looked_up_on, price_cents,
             original_hundredths, original_currency, source, rides, fare_kind
             FROM price_observations ORDER BY looked_up_on, observation_id",
        )?;
        let rows = statement.query_map([], |row| {
            let hundredths: Option<u32> = row.get(5)?;
            let currency: Option<String> = row.get(6)?;
            let rides: String = row.get(8)?;
            Ok((
                PriceObservation {
                    run: RunDescription {
                        from_station: row.get::<_, String>(0)?.into(),
                        to_station: row.get::<_, String>(1)?.into(),
                        local_departure: row.get(2)?,
                        rides: Vec::new(),
                    },
                    looked_up_on: row.get(3)?,
                    price: EuroCents(row.get(4)?),
                    original: hundredths.zip(currency).map(|(hundredths, currency)| {
                        ForeignAmount {
                            hundredths,
                            currency: currency.into(),
                        }
                    }),
                    source: row.get::<_, String>(7)?.into(),
                    fare_kind: FareKind::from_text(&row.get::<_, String>(9)?),
                },
                rides,
            ))
        })?;
        let mut observations = Vec::new();
        for row in rows {
            let (mut observation, rides) = row?;
            observation.run.rides =
                serde_json::from_str(&rides).map_err(StorageError::ObservationRides)?;
            observations.push(observation);
        }
        Ok(observations)
    }

    /// Deletes the live prices looked up before a day, and returns how many went.
    ///
    /// # Errors
    ///
    /// Returns an error when the query fails.
    pub fn delete_price_observations_before(&self, day: NaiveDate) -> Result<usize, StorageError> {
        Ok(self
            .connection()
            .prepare_cached("DELETE FROM price_observations WHERE looked_up_on < ?1")?
            .execute([day])?)
    }
}

/// Stores a 64-bit key in SQLite, whose integers are signed, by keeping its bits.
fn sqlite_integer(value: u64) -> i64 {
    i64::from_ne_bytes(value.to_ne_bytes())
}

/// Returns the current time in Unix seconds.
fn unix_seconds_now() -> i64 {
    let since_epoch = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since_epoch.as_secs()).unwrap_or(i64::MAX)
}

fn write_setting(
    connection: &Connection,
    setting_key: &str,
    setting_value: &str,
) -> rusqlite::Result<()> {
    connection
        .prepare_cached(
            "INSERT OR REPLACE INTO settings (setting_key, setting_value) VALUES (?1, ?2)",
        )?
        .execute(params![setting_key, setting_value])?;
    Ok(())
}

fn write_head(connection: &Connection, change: &StorageChange) -> rusqlite::Result<()> {
    for slot in &change.replaced_slots {
        connection
            .prepare_cached("DELETE FROM heads WHERE space = ?1 AND slot = ?2")?
            .execute(params![change.space.0, slot.0.cast_signed()])?;
    }
    connection
        .prepare_cached(
            "INSERT OR REPLACE INTO heads (space, slot, copy, blob) VALUES (?1, ?2, ?3, ?4)",
        )?
        .execute(params![
            change.space.0,
            change.head.version.slot.0.cast_signed(),
            change.head.copy.0,
            change.head.blob.0,
        ])?;
    Ok(())
}

fn write_trip(connection: &Connection, saved: &SavedTrip) -> Result<(), StorageError> {
    let trip = &saved.trip;
    // The place limit in `btt_model::edit` keeps the count far below `i64::MAX`.
    let place_count = i64::try_from(trip.itinerary.place_count()).unwrap_or(i64::MAX);
    connection
        .prepare_cached(
            "INSERT OR REPLACE INTO trips
                (trip_id, name, start_date, place_count, updated_at, document)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )?
        .execute(params![
            trip.id.0.as_bytes(),
            trip.name.as_str(),
            trip.start_date,
            place_count,
            i64::try_from(saved.edited_at).unwrap_or(i64::MAX),
            trip_to_document(trip)?,
        ])?;
    Ok(())
}

/// Inserts a traveller, or replaces the one with the same ID and keeps its position.
fn write_traveller(connection: &Connection, traveller: &Traveller) -> Result<(), StorageError> {
    let document = serde_json::to_string(traveller)?;
    connection
        .prepare_cached(
            "INSERT INTO travellers (traveller_id, position, document)
             VALUES (?1, (SELECT COALESCE(MAX(position), 0) + 1 FROM travellers), ?2)
             ON CONFLICT (traveller_id) DO UPDATE SET document = excluded.document",
        )?
        .execute(params![traveller.id.0.as_bytes(), document])?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use btt_model::GeoCoordinates;
    use btt_sync::{DeviceContent, Environment, Session};

    use super::*;

    fn save_trip(storage: &Storage, trip: &Trip) {
        let saved_trips = vec![SavedTrip {
            trip: trip.clone(),
            edited_at: 5,
        }];
        storage
            .apply_change(&SessionChange {
                saved_trips,
                ..SessionChange::default()
            })
            .unwrap();
    }

    fn save_travellers(storage: &Storage, travellers: &[Traveller]) {
        storage
            .apply_change(&SessionChange {
                saved_travellers: travellers.to_vec(),
                ..SessionChange::default()
            })
            .unwrap();
    }

    fn example_trip() -> Trip {
        trip_from_document(include_str!("../../btt-model/tests/fixtures/trip_v1.json")).unwrap()
    }

    #[test]
    fn a_setting_is_none_until_saved_and_then_replaced_by_each_save() {
        let storage = Storage::open_in_memory().unwrap();
        assert_eq!(storage.setting("example").unwrap(), None);
        storage.set_setting("example", "one").unwrap();
        storage.set_setting("example", "two").unwrap();
        assert_eq!(storage.setting("example").unwrap().as_deref(), Some("two"));
    }

    #[test]
    fn saved_trips_load_and_list() {
        let storage = Storage::open_in_memory().unwrap();
        let trip = example_trip();
        save_trip(&storage, &trip);

        assert_eq!(storage.load_trip(trip.id).unwrap(), Some(trip.clone()));
        let summaries = storage.list_trips().unwrap();
        assert_eq!(summaries.len(), 1);
        assert_eq!(summaries[0].trip_id, trip.id);
        assert_eq!(summaries[0].place_count, 3);
        assert_eq!(summaries[0].start_date, trip.start_date);
        assert_eq!(summaries[0].route, trip.summary_route());
        assert_eq!(summaries[0].route.len(), 3);
        assert_eq!(
            summaries[0]
                .route
                .iter()
                .map(|stop| stop.arrives_by_night)
                .collect::<Vec<_>>(),
            [false, false, true]
        );
    }

    #[test]
    fn travellers_keep_their_order_and_replace_on_save() {
        let storage = Storage::open_in_memory().unwrap();
        let birth_date = NaiveDate::from_ymd_opt(1990, 3, 4).unwrap();
        let mut first = Traveller::new("First".into(), birth_date, "NL".into());
        let second = Traveller::new("Second".into(), birth_date, "DE".into());
        save_travellers(&storage, &[first.clone(), second.clone()]);
        first.name = "Renamed".into();
        save_travellers(&storage, &[first.clone()]);
        assert_eq!(
            storage.list_travellers().unwrap(),
            vec![first.clone(), second]
        );
        storage
            .apply_change(&SessionChange {
                removed_travellers: vec![first.id],
                ..SessionChange::default()
            })
            .unwrap();
        assert_eq!(storage.list_travellers().unwrap().len(), 1);
    }

    /// A database written before the quote cache existed has the first three migrations applied.
    /// Migrations may only be appended, so opening it must add the quote cache and nothing else.
    #[test]
    fn a_database_with_the_first_three_migrations_opens() {
        let mut connection = Connection::open_in_memory().unwrap();
        Migrations::new(SCHEMA_MIGRATIONS[..3].to_vec())
            .to_latest(&mut connection)
            .unwrap();
        let storage = Storage::from_connection(connection).unwrap();
        storage.store_quote("key", "one").unwrap();
        assert_eq!(storage.list_travellers().unwrap(), Vec::new());
    }

    #[test]
    fn quotes_are_kept_and_replaced() {
        let storage = Storage::open_in_memory().unwrap();
        assert_eq!(storage.cached_quote("key", 60).unwrap(), None);
        storage.store_quote("key", "one").unwrap();
        assert_eq!(
            storage.cached_quote("key", 60).unwrap().as_deref(),
            Some("one")
        );
        storage.store_quote("key", "two").unwrap();
        assert_eq!(
            storage.cached_quote("key", 60).unwrap().as_deref(),
            Some("two")
        );
        // A document older than the age asked for is not returned.
        assert_eq!(storage.cached_quote("key", -1).unwrap(), None);
    }

    /// A live price of one ride, looked up on a day of July 2026.
    fn price_observation(looked_up_on: u32, departure_hour: u32) -> PriceObservation {
        let looked_up_on = NaiveDate::from_ymd_opt(2026, 7, looked_up_on).unwrap();
        PriceObservation {
            run: RunDescription {
                from_station: "Basel SBB".into(),
                to_station: "Bern".into(),
                local_departure: looked_up_on.and_hms_opt(departure_hour, 0, 0).unwrap(),
                rides: vec![btt_model::RideDescription {
                    operator: "sbb".into(),
                    category: "IC".into(),
                    from_country: Some("CH".into()),
                    to_country: Some("CH".into()),
                    distance_metres: 95_000,
                    track_length: Some(btt_model::RideTrackLength {
                        along_stops_metres: 107_000,
                        shortest_metres: 106_800,
                    }),
                    offers_berths: false,
                    train: "".into(),
                    from_region: "".into(),
                }],
            },
            price: EuroCents(4210),
            original: Some(ForeignAmount {
                hundredths: 3920,
                currency: "CHF".into(),
            }),
            looked_up_on,
            source: "SBB booking site".into(),
            fare_kind: FareKind::Fixed,
        }
    }

    #[test]
    fn price_observations_round_trip_once_per_departure_and_day() {
        let storage = Storage::open_in_memory().unwrap();
        let later = price_observation(3, 9);
        let earlier = price_observation(2, 9);
        assert!(storage.store_price_observation(&later).unwrap());
        assert!(storage.store_price_observation(&earlier).unwrap());
        // The same departure looked up again on the same day keeps the first price.
        let mut again = earlier.clone();
        again.price = EuroCents(9999);
        assert!(!storage.store_price_observation(&again).unwrap());
        assert_eq!(
            storage.list_price_observations().unwrap(),
            vec![earlier.clone(), later.clone()]
        );
        let deleted = storage
            .delete_price_observations_before(later.looked_up_on)
            .unwrap();
        assert_eq!(deleted, 1);
        assert_eq!(storage.list_price_observations().unwrap(), vec![later]);
    }

    #[test]
    fn saving_again_replaces_the_trip() {
        let storage = Storage::open_in_memory().unwrap();
        let mut trip = example_trip();
        save_trip(&storage, &trip);
        trip.name = "Renamed".into();
        save_trip(&storage, &trip);
        assert_eq!(storage.list_trips().unwrap().len(), 1);
        assert_eq!(storage.load_trip(trip.id).unwrap().unwrap().name, "Renamed");
    }

    #[test]
    fn a_session_continues_from_the_saved_heads() {
        let storage = Storage::open_in_memory().unwrap();
        let trip = example_trip();
        let mut session = Session::default();
        let mut next_byte = 0_u8;
        let mut fill_random_bytes = |bytes: &mut [u8]| {
            for byte in bytes {
                *byte = next_byte;
                next_byte = next_byte.wrapping_add(1);
            }
        };
        let mut environment = Environment {
            now: 10,
            fill_random_bytes: &mut fill_random_bytes,
        };
        let saved = SavedTrip {
            trip: trip.clone(),
            edited_at: 5,
        };
        let traveller = Traveller::new("First".into(), trip.start_date, "NL".into());
        let change = session
            .synchronize_everything(
                &DeviceContent {
                    name: "Laptop",
                    trips: std::slice::from_ref(&saved),
                    travellers: std::slice::from_ref(&traveller),
                },
                &mut environment,
            )
            .unwrap();
        storage.apply_change(&change).unwrap();
        let mut renamed = trip.clone();
        renamed.name = "Renamed".into();
        let change = session
            .save_trip(renamed.clone(), &mut environment)
            .unwrap();
        storage.apply_change(&change).unwrap();

        let restored = Session::restore(
            storage.synchronization_settings().unwrap(),
            storage.list_heads().unwrap(),
        );
        let objects = restored.list_restored_objects();
        assert_eq!(objects.saved_travellers, [traveller]);
        assert_eq!(objects.saved_trips, storage.list_saved_trips().unwrap());
        assert_eq!(objects.saved_trips[0].trip, renamed);

        // A trip that is removed from all devices also loses its heads.
        let head_count = storage.list_heads().unwrap().len();
        let change = session.remove_trip(trip.id, &mut environment).unwrap();
        storage.apply_change(&change).unwrap();
        assert_eq!(storage.list_heads().unwrap().len(), head_count - 1);
        assert_eq!(storage.list_saved_trips().unwrap(), []);
    }

    #[test]
    fn deleted_trips_are_gone() {
        let storage = Storage::open_in_memory().unwrap();
        let trip = example_trip();
        save_trip(&storage, &trip);
        storage
            .apply_change(&SessionChange {
                removed_trips: vec![trip.id],
                ..SessionChange::default()
            })
            .unwrap();
        assert_eq!(storage.load_trip(trip.id).unwrap(), None);
    }

    #[test]
    fn place_searches_round_trip_through_the_cache() {
        let storage = Storage::open_in_memory().unwrap();
        let results = vec![PlaceSearchResult {
            name: "Wien".into(),
            context: "Österreich".into(),
            coordinates: GeoCoordinates::from_degrees(48.208_4, 16.372_5).unwrap(),
        }];
        assert_eq!(storage.cached_place_search("en:wien").unwrap(), None);
        storage.store_place_search("en:wien", &results).unwrap();
        assert_eq!(
            storage.cached_place_search("en:wien").unwrap(),
            Some(results)
        );
    }

    #[test]
    fn leg_results_round_trip_and_old_namespaces_go() {
        use btt_model::{
            DurationMinutes, Journey, LegPlan, LegPlanStation, LegPlanStationIndex,
            NoJourneyReason, StationWay, TrainLabel, TrainRide, UnixTimeMinutes, WayToStationMode,
        };

        let storage = Storage::open_in_memory().unwrap();
        let station = |name: &str| LegPlanStation {
            name: name.into(),
            coordinates: GeoCoordinates::from_degrees(50.9430, 6.9589).unwrap(),
            time_zone: "Europe/Berlin".into(),
        };
        let found = LegPlanningResult::Found(Box::new(LegPlan {
            chosen_journey: Journey {
                access: StationWay {
                    duration: DurationMinutes(4),
                    distance_meters: 300,
                    mode: WayToStationMode::Walk,
                },
                first_ride: TrainRide {
                    boarding_station: LegPlanStationIndex(0),
                    departure_time: UnixTimeMinutes(29_000_000),
                    alighting_station: LegPlanStationIndex(1),
                    arrival_time: UnixTimeMinutes(29_000_120),
                    train_label: TrainLabel {
                        category: "ICE".into(),
                        number: "913".into(),
                        operator: "db-fernverkehr".into(),
                        agency: "DB Fernverkehr AG".into(),
                    },
                    offers_berths: true,
                    intermediate_station_coordinates: smallvec::smallvec![
                        GeoCoordinates::from_degrees(50.5, 7.5).unwrap()
                    ],
                    intermediate_stops: Vec::new(),
                    path_coordinates: Vec::new(),
                    layout_links: Vec::new(),
                    track_length: None,
                },
                later_rides: smallvec::SmallVec::new(),
                arrival_footpath: None,
                egress: StationWay {
                    duration: DurationMinutes(22),
                    distance_meters: 1700,
                    mode: WayToStationMode::LocalTransport,
                },
                sleeping_ride: None,
                cost_parts: None,
                alternative_kind: None,
            },
            alternative_journeys: smallvec::SmallVec::new(),
            station_table: smallvec::smallvec![station("Köln Hbf"), station("Frankfurt Hbf")],
            follows_traveller_choice: true,
            best_journey_cost: 300,
            pass_options: smallvec::SmallVec::new(),
            departure_window: None,
        }));
        // A key with the highest bit set checks the conversion to SQLite's signed integers.
        let high_key = u64::MAX - 7;
        storage.store_leg_result(high_key, 2, &found).unwrap();
        let none = LegPlanningResult::NoJourneyFound(NoJourneyReason::NoConnectionInWindow);
        storage.store_leg_result(3, 1, &none).unwrap();
        assert_eq!(storage.cached_leg_result(high_key).unwrap(), Some(found));
        assert_eq!(storage.delete_leg_results_outside(2).unwrap(), 1);
        assert_eq!(storage.cached_leg_result(3).unwrap(), None);
    }

    #[test]
    fn data_survives_reopening_the_file() {
        let directory = std::env::temp_dir().join(format!("btt-storage-{}", Uuid::now_v7()));
        std::fs::create_dir_all(&directory).unwrap();
        let path = directory.join("btt.sqlite3");
        let trip = example_trip();
        save_trip(&Storage::open(&path).unwrap(), &trip);
        assert_eq!(
            Storage::open(&path).unwrap().load_trip(trip.id).unwrap(),
            Some(trip)
        );
        std::fs::remove_dir_all(&directory).unwrap();
    }
}
