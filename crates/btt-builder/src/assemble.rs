//! Steps 8 and 9: splits trips into RAPTOR routes and assembles the bundle.
//!
//! `BundleBuilder` from `btt-timetable` groups trips by stop pattern and splits them into routes
//! where no trip overtakes another. Doing both in the bundle builder keeps one implementation,
//! which the router tests use too.

use std::path::Path;

use btt_model::{GeoCoordinates, Latitude, Longitude};
use btt_timetable::{
    BundleBuilder, BundleStationIndex, FeedAttributionInput, StationInput, TimetableBundle,
};
use std::num::NonZeroU32;

use crate::config::FeedConfig;
use crate::database::{WorkDatabase, sql_string};
use crate::error::BuildError;
use crate::load::ValidityWindow;
use crate::resolve::ResolvedTrip;

/// Assembles the bundle from the bundle stations, footpaths and resolved trips.
///
/// # Errors
///
/// Returns an error when a query fails or the bundle builder rejects the input.
pub(crate) fn assemble_bundle(
    database: &WorkDatabase,
    trips: Vec<ResolvedTrip>,
    attributions: Vec<FeedAttributionInput>,
    window: ValidityWindow,
    bundle_version: u32,
) -> Result<TimetableBundle, BuildError> {
    let mut builder = BundleBuilder::new(window.start, window.days, bundle_version)?;

    let mut statement = database.connection.prepare(
        "SELECT name, latitude, longitude, time_zone, trainline_station_id
         FROM bundle_stations ORDER BY bundle_station_id",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let latitude: f64 = row.get(1)?;
        let longitude: f64 = row.get(2)?;
        let trainline_station_id: Option<i32> = row.get(4)?;
        builder.add_station(StationInput {
            name: row.get(0)?,
            // Feed coordinates were checked on load, so a failure here means a corrupt row,
            // which gets the zero point rather than stopping the build.
            coordinates: GeoCoordinates::from_degrees(latitude, longitude).unwrap_or(
                GeoCoordinates {
                    latitude: Latitude::ZERO,
                    longitude: Longitude::ZERO,
                },
            ),
            time_zone: row.get(3)?,
            trainline_station_id: trainline_station_id
                .and_then(|id| u32::try_from(id).ok())
                .and_then(NonZeroU32::new),
        })?;
    }

    let mut statement = database.connection.prepare(
        "SELECT from_station, to_station, duration_minutes FROM footpaths
         ORDER BY from_station, duration_minutes, to_station",
    )?;
    let mut rows = statement.query([])?;
    while let Some(row) = rows.next()? {
        let duration_minutes: i16 = row.get(2)?;
        builder.add_footpath(
            BundleStationIndex(row.get(0)?),
            BundleStationIndex(row.get(1)?),
            u16::try_from(duration_minutes).unwrap_or(1),
        );
    }

    for resolved in trips {
        builder.add_trip(resolved.trip);
    }
    for attribution in attributions {
        builder.add_attribution(attribution);
    }
    Ok(builder.build()?)
}

/// Reads the license of a feed from the Transitous feed configuration of its country.
///
/// Falls back to the license in the builder configuration when the file has no entry with a
/// license for the feed. Without either, the license is unknown, so a gap shows up in the
/// bundle instead of stopping the build.
pub(crate) fn feed_attribution(
    database: &WorkDatabase,
    feed: &FeedConfig,
    country_config: &Path,
) -> FeedAttributionInput {
    let path = country_config.display().to_string().replace('\\', "/");
    // JSON path functions tolerate missing fields, where `read_json` infers one struct type for
    // all sources and fails on a field that only some of them have.
    let query = format!(
        "WITH document AS (SELECT CAST(content AS JSON) AS content FROM read_text({})),
         sources AS (
             SELECT unnest(json_extract(content, '$.sources[*]')) AS source FROM document
         )
         SELECT json_extract_string(source, '$.license.\"spdx-identifier\"'),
                coalesce(json_extract_string(source, '$.license.url'),
                         json_extract_string(source, '$.url'))
         FROM sources
         WHERE json_extract_string(source, '$.name') = {}
           AND json_extract(source, '$.license') IS NOT NULL
         LIMIT 1",
        sql_string(&path),
        sql_string(feed.source_name()),
    );
    let found: Result<(Option<String>, Option<String>), _> =
        database
            .connection
            .query_row(&query, [], |row| Ok((row.get(0)?, row.get(1)?)));
    let (license, url) = match found {
        Ok(values) => values,
        Err(error) => {
            if feed.license.is_none() {
                tracing::warn!(feed = feed.mirror_name, %error, "no license found in the Transitous configuration");
            }
            (None, None)
        }
    };
    // A license from the Transitous configuration wins, with its own URL.
    let (license, url) = match license {
        Some(license) => (Some(license), url),
        None => (feed.license.clone(), feed.license_url.clone()),
    };
    FeedAttributionInput {
        feed_name: feed.mirror_name.clone(),
        license: license.unwrap_or_else(|| "unknown".to_owned()),
        url: url.unwrap_or_default(),
    }
}

/// Writes which bundle station each feed stop became, as a CSV file with the columns
/// `feed`, `stop_id` and `bundle_station`. The bundle doesn't need it, but tools that compare
/// the bundle with its feeds, such as the comparison with MOTIS, look stops up in it.
///
/// # Errors
///
/// Returns an error when the query or the file fails.
pub fn write_station_map(database: &WorkDatabase, path: &Path) -> Result<(), BuildError> {
    database.run(&format!(
        "COPY (
             SELECT stops.feed_id AS feed, stops.stop_id, bundle.bundle_station_id AS bundle_station
             FROM feed_stops AS stops
             JOIN feed_station_bundle_ids AS bundle USING (feed_id, station_key)
             ORDER BY feed, stop_id
         ) TO {} (HEADER, DELIMITER ',');",
        sql_string(&path.display().to_string().replace('\\', "/"))
    ))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    //! Demonstrations for assembling the bundle and reading the license of a feed.

    use btt_timetable::LoadedTimetableBundle;

    use crate::assemble::{assemble_bundle, feed_attribution, write_station_map};
    use crate::feed_testing::{FixtureFeed, create_feed_database};
    use crate::resolve::resolve_trips;

    /// The stations, footpaths and trips of a matched feed form a bundle.
    #[test]
    fn assembles_a_bundle_from_a_matched_feed() {
        let fixture = FixtureFeed::write("assemble");
        let database = fixture.match_database();
        let window = fixture.window();
        let trips = resolve_trips(
            &database,
            &[fixture.feed()],
            &fixture.config.night_train_categories,
            window,
        )
        .unwrap();
        let attribution = feed_attribution(&database, fixture.feed(), &fixture.country_config_path);
        assert_eq!(attribution.license, "CC-BY-4.0");
        assert_eq!(attribution.url, "https://example.org/license");

        let bundle = assemble_bundle(&database, trips, vec![attribution], window, 1).unwrap();
        let loaded = LoadedTimetableBundle::from_bundle(&bundle).unwrap();
        assert_eq!((loaded.station_count(), loaded.trip_count()), (4, 2));
    }

    /// The station map lists the bundle station of each feed stop.
    #[test]
    fn writes_the_bundle_station_of_each_stop() {
        let fixture = FixtureFeed::write("station-map");
        let database = fixture.match_database();
        let path = fixture.directory.join("station-map.csv");
        write_station_map(&database, &path).unwrap();
        let map = std::fs::read_to_string(&path).unwrap();
        let lines: Vec<&str> = map.lines().collect();
        assert_eq!(lines[0], "feed,stop_id,bundle_station");
        assert_eq!(lines.len(), 5);
        assert!(lines[1].starts_with("at_Rail,frankfurt,"));
    }

    /// A feed without any listed license has an unknown license.
    ///
    /// The gap then shows in the bundle, and the build continues.
    #[test]
    fn a_feed_without_a_license_has_an_unknown_one() {
        let fixture = FixtureFeed::write("unknown-license");
        let database = create_feed_database(&fixture.directory);
        let country_config = fixture.directory.join("empty.json");
        std::fs::write(&country_config, r#"{"sources": []}"#).unwrap();
        let attribution = feed_attribution(&database, fixture.feed(), &country_config);
        assert_eq!(attribution.license, "unknown");
        assert_eq!(attribution.url, "");
    }
}
