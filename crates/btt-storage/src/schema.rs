//! The schema of the database, as a list of migrations.
//!
//! A database of any earlier BTT version is brought to the current schema, so a migration is
//! never changed after a release and new ones are added at the end.

use rusqlite_migration::M;

/// Schema migrations in order. `rusqlite_migration` records the applied count in SQLite's
/// `user_version`.
pub(crate) const SCHEMA_MIGRATIONS: &[M<'static>] = &[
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
];

#[cfg(test)]
mod tests {
    //! Demonstrations for the schema migrations.

    use rusqlite_migration::Migrations;

    use crate::schema::SCHEMA_MIGRATIONS;

    /// Every migration applies to an empty database, one after the other.
    #[test]
    fn the_migrations_apply_to_an_empty_database() {
        Migrations::from_slice(SCHEMA_MIGRATIONS)
            .validate()
            .unwrap();
    }
}
