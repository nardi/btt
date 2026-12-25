//! The build pipeline, from downloaded feeds to an assembled timetable bundle.
//!
//! `run_pipeline` runs the steps in their order on one working database. It exists apart from the
//! binary, so that tests can build a bundle from fixture feeds without a download.

use std::path::PathBuf;
use std::time::Instant;

use btt_timetable::TimetableBundle;

use crate::assemble::{assemble_bundle, feed_attribution};
use crate::config::{FeedConfig, FeedFormat};
use crate::database::WorkDatabase;
use crate::dedup::{MergeCounts, join_continuations, link_berths, merge_duplicate_trips};
use crate::error::BuildError;
use crate::feed_archive::FeedArchive;
use crate::load::{ValidityWindow, load_feed};
use crate::netex::load_netex_feed;
use crate::resolve::resolve_trips;
use crate::stations::{compute_footpaths, match_stations, nearby_station_pairs};

/// A feed ready to load: its configuration, its ZIP and its country's Transitous configuration.
pub struct FeedInput<'config> {
    /// How to read the feed.
    pub config: &'config FeedConfig,
    /// The downloaded feed ZIP.
    pub zip_path: PathBuf,
    /// The Transitous feed configuration of the feed's country, for its license.
    pub country_config_path: PathBuf,
}

/// Everything the pipeline reads.
pub struct PipelineInputs<'config> {
    /// The feeds to build from.
    pub feeds: Vec<FeedInput<'config>>,
    /// The Trainline stations dataset.
    pub trainline_stations_csv: PathBuf,
    /// Words stripped from station names before matching.
    pub station_name_stopwords: &'config [String],
    /// Train categories that stand for trains with couchettes or sleepers.
    pub night_train_categories: &'config [String],
    /// Days the bundle covers.
    pub window: ValidityWindow,
    /// Version of the data as `yyyymmddNN`.
    pub bundle_version: u32,
}

/// What the pipeline produces.
pub struct PipelineOutcome {
    /// The assembled bundle.
    pub bundle: TimetableBundle,
    /// Merges between each pair of feeds.
    pub merge_counts: MergeCounts,
}

/// Creates the schema in an empty working database and runs steps 2 to 9.
///
/// # Errors
///
/// Returns the error of the first step that fails.
pub fn run_pipeline(
    database: &WorkDatabase,
    inputs: &PipelineInputs<'_>,
) -> Result<PipelineOutcome, BuildError> {
    database.run(include_str!("../sql/01_schema.sql"))?;
    for feed in &inputs.feeds {
        let started = Instant::now();
        match feed.config.format {
            FeedFormat::Gtfs => {
                let archive = FeedArchive::open(&feed.zip_path)?;
                load_feed(database, &archive, feed.config, inputs.window)?;
            }
            FeedFormat::Netex => {
                let trips = load_netex_feed(database, &feed.zip_path, feed.config, inputs.window)?;
                tracing::info!(feed = feed.config.mirror_name, trips, "read NeTEx feed");
            }
        }
        tracing::info!(feed = feed.config.mirror_name, elapsed = ?started.elapsed(), "loaded feed");
    }

    let started = Instant::now();
    match_stations(
        database,
        &inputs.trainline_stations_csv,
        inputs.station_name_stopwords,
    )?;
    compute_footpaths(database)?;
    tracing::info!(elapsed = ?started.elapsed(), "matched stations and computed footpaths");

    let started = Instant::now();
    let feed_configs: Vec<&FeedConfig> = inputs.feeds.iter().map(|feed| feed.config).collect();
    let resolved = resolve_trips(
        database,
        &feed_configs,
        inputs.night_train_categories,
        inputs.window,
    )?;
    tracing::info!(trips = resolved.len(), elapsed = ?started.elapsed(), "resolved trips to UTC");

    let started = Instant::now();
    let nearby = nearby_station_pairs(database)?;
    let (mut trips, merge_counts) = merge_duplicate_trips(resolved, &nearby);
    let linked = link_berths(&mut trips, &nearby);
    let joined = join_continuations(&mut trips, &nearby);
    tracing::info!(
        trips = trips.len(),
        linked,
        joined,
        elapsed = ?started.elapsed(),
        "merged duplicate trips, linked split night trains and joined continuations"
    );

    let attributions = inputs
        .feeds
        .iter()
        .map(|feed| feed_attribution(database, feed.config, &feed.country_config_path))
        .collect();
    let started = Instant::now();
    let bundle = assemble_bundle(
        database,
        trips,
        attributions,
        inputs.window,
        inputs.bundle_version,
    )?;
    tracing::info!(elapsed = ?started.elapsed(), "assembled the bundle");
    Ok(PipelineOutcome {
        bundle,
        merge_counts,
    })
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the pipeline. The integration tests of the crate run it on more feeds.

    use btt_timetable::LoadedTimetableBundle;

    use crate::database::WorkDatabase;
    use crate::error::BuildError;
    use crate::feed_archive::FeedArchiveError;
    use crate::feed_testing::FixtureFeed;
    use crate::pipeline::{FeedInput, PipelineInputs, PipelineOutcome, run_pipeline};

    /// Returns the inputs of a build of the fixture feed.
    fn inputs_of(fixture: &FixtureFeed) -> PipelineInputs<'_> {
        PipelineInputs {
            feeds: vec![FeedInput {
                config: fixture.feed(),
                zip_path: fixture.zip_path.clone(),
                country_config_path: fixture.country_config_path.clone(),
            }],
            trainline_stations_csv: fixture.trainline_stations_csv.clone(),
            station_name_stopwords: &fixture.config.station_name_stopwords,
            night_train_categories: &fixture.config.night_train_categories,
            window: fixture.window(),
            bundle_version: 2_026_102_000,
        }
    }

    /// The pipeline builds a timetable bundle from the downloaded files.
    #[test]
    fn builds_a_bundle_from_a_feed() {
        let fixture = FixtureFeed::write("pipeline");
        let database = WorkDatabase::open(None, &fixture.directory, false).unwrap();
        let outcome: PipelineOutcome = run_pipeline(&database, &inputs_of(&fixture)).unwrap();
        let bundle = LoadedTimetableBundle::from_bundle(&outcome.bundle).unwrap();
        assert_eq!((bundle.station_count(), bundle.trip_count()), (4, 2));
        assert_eq!(bundle.bundle_version(), 2_026_102_000);
        // One feed has no copies of its trains in another feed.
        assert!(outcome.merge_counts.is_empty());
    }

    /// A feed ZIP that does not exist stops the build.
    #[test]
    fn a_missing_feed_stops_the_build() {
        let fixture = FixtureFeed::write("pipeline-missing-feed");
        let database = WorkDatabase::open(None, &fixture.directory, false).unwrap();
        let mut inputs = inputs_of(&fixture);
        inputs.feeds[0].zip_path = fixture.directory.join("missing.zip");
        let result = run_pipeline(&database, &inputs);
        assert!(matches!(
            result,
            Err(BuildError::FeedArchive(FeedArchiveError::Io { .. }))
        ));
    }
}
