//! A small fixture feed for the demonstrations of the build steps.
//!
//! Most build steps read what earlier steps wrote to the working database. These helpers write one
//! GTFS feed with its configuration files into a temporary directory and run the earlier steps on
//! an in-memory database. A demonstration then needs no download and shows only its own step.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use chrono::NaiveDate;

use crate::config::{BuilderConfig, FeedConfig};
use crate::database::WorkDatabase;
use crate::feed_archive::FeedArchive;
use crate::load::{ValidityWindow, load_feed};
use crate::pipeline::{FeedInput, PipelineInputs, PipelineOutcome, run_pipeline};
use crate::stations::{compute_footpaths, match_stations};

/// Builder configuration for the fixture feed.
const CONFIGURATION: &str = r#"
validity_window_days = 3
night_train_categories = ["NJ"]

[[feed]]
mirror_name = "at_Rail"
[feed.train_label]
field = "trip_short_name"
pattern = '^(?<category>[A-Za-z]+)\s*(?<number>\d+)$'
category_field = "route_short_name"
"#;

/// Stopword file for the fixture feed.
const STOPWORDS: &str = r#"stopwords = ["hbf"]"#;

/// Files of the fixture feed. A night train runs from Köln through Frankfurt to Wien, a regional
/// train runs from Frankfurt Süd to Frankfurt Hbf, and a bus runs next to them.
const FEED_FILES: &[(&str, &str)] = &[
    (
        "agency.txt",
        "agency_id,agency_name,agency_url,agency_timezone\n\
         oebb,ÖBB,https://www.oebb.at,Europe/Vienna\n",
    ),
    (
        "routes.txt",
        "route_id,agency_id,route_short_name,route_type\n\
         nj,oebb,NJ,105\n\
         rb,oebb,RB,106\n\
         bus,oebb,100,3\n",
    ),
    (
        "trips.txt",
        "route_id,service_id,trip_id,trip_short_name\n\
         nj,daily,nj-421,NJ 421\n\
         rb,daily,rb-4711,RB 4711\n\
         bus,daily,bus-1,1\n",
    ),
    (
        "stops.txt",
        "stop_id,stop_name,stop_lat,stop_lon\n\
         koeln,Köln Hbf,50.9430,6.9589\n\
         frankfurt,Frankfurt(Main)Hbf,50.1070,8.6630\n\
         frankfurt-sued,Frankfurt(Main)Süd,50.0996,8.6862\n\
         wien,Wien Hbf,48.1852,16.3761\n",
    ),
    (
        "stop_times.txt",
        "trip_id,arrival_time,departure_time,stop_id,stop_sequence\n\
         nj-421,20:00:00,20:00:00,koeln,1\n\
         nj-421,22:00:00,22:10:00,frankfurt,2\n\
         nj-421,31:00:00,31:00:00,wien,3\n\
         rb-4711,19:00:00,19:00:00,frankfurt-sued,1\n\
         rb-4711,19:05:00,19:05:00,frankfurt,2\n\
         bus-1,10:00:00,10:00:00,koeln,1\n\
         bus-1,12:00:00,12:00:00,frankfurt,2\n",
    ),
    (
        "calendar.txt",
        "service_id,monday,tuesday,wednesday,thursday,friday,saturday,sunday,start_date,end_date\n\
         daily,1,1,1,1,1,1,1,20261001,20261031\n",
    ),
];

/// The Trainline stations of the fixture feed.
const TRAINLINE_STATIONS: &str = "\
id;name;uic;latitude;longitude;is_city;db_id;time_zone;same_as;parent_station_id;uic8_sncf;entur_id
1;Köln Hbf;8000207;50.943029;6.958729;f;8000207;Europe/Berlin;;;;
2;Frankfurt (Main) Hbf;8000105;50.107145;8.663789;f;8000105;Europe/Berlin;;;;
3;Frankfurt (Main) Süd;8002041;50.099365;8.686457;f;8002041;Europe/Berlin;;;;
4;Wien Hbf;8103000;48.185184;16.376413;f;;Europe/Vienna;;;;
";

/// Transitous configuration of the fixture feed's country.
const TRANSITOUS_CONFIGURATION: &str = r#"{"sources": [
    {"name": "Rail", "license": {"spdx-identifier": "CC-BY-4.0", "url": "https://example.org/license"}}
]}"#;

/// Creates an empty temporary directory for one demonstration.
pub(crate) fn create_temporary_directory(name: &str) -> PathBuf {
    let directory = std::env::temp_dir().join(format!("btt-builder-{name}-{}", std::process::id()));
    // A directory left by an earlier process with the same ID can hold stale files.
    let _ = std::fs::remove_dir_all(&directory);
    std::fs::create_dir_all(&directory).unwrap();
    directory
}

/// Writes a ZIP with the given file names and contents.
pub(crate) fn write_zip(path: &Path, files: &[(&str, &str)]) {
    let mut writer = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
    for (name, contents) in files {
        writer
            .start_file(*name, zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(contents.as_bytes()).unwrap();
    }
    writer.finish().unwrap();
}

/// Opens an in-memory database that has the empty feed tables. It does not install the `zipfs`
/// extension, which needs the network.
pub(crate) fn create_feed_database(directory: &Path) -> WorkDatabase {
    let database = WorkDatabase::open(None, directory, false).unwrap();
    database.run(include_str!("../sql/01_schema.sql")).unwrap();
    database
}

/// The files of the fixture feed in a temporary directory, with the parsed configuration.
pub(crate) struct FixtureFeed {
    /// Directory that holds all files of the fixture.
    pub(crate) directory: PathBuf,
    /// The builder configuration file.
    pub(crate) config_path: PathBuf,
    /// The stopword file.
    pub(crate) stopwords_path: PathBuf,
    /// The feed ZIP.
    pub(crate) zip_path: PathBuf,
    /// The Trainline stations file.
    pub(crate) trainline_stations_csv: PathBuf,
    /// The Transitous configuration of the feed's country.
    pub(crate) country_config_path: PathBuf,
    /// The configuration read from `config_path` and `stopwords_path`.
    pub(crate) config: BuilderConfig,
}

impl FixtureFeed {
    /// Writes the files into a new temporary directory named after a demonstration.
    pub(crate) fn write(name: &str) -> Self {
        let directory = create_temporary_directory(name);
        let write = |file_name: &str, contents: &str| {
            let path = directory.join(file_name);
            std::fs::write(&path, contents).unwrap();
            path
        };
        let config_path = write("builder.toml", CONFIGURATION);
        let stopwords_path = write("stopwords.toml", STOPWORDS);
        let trainline_stations_csv = write("stations.csv", TRAINLINE_STATIONS);
        let country_config_path = write("at.json", TRANSITOUS_CONFIGURATION);
        let zip_path = directory.join("at_Rail.gtfs.zip");
        write_zip(&zip_path, FEED_FILES);
        let config = BuilderConfig::read(&config_path, &stopwords_path).unwrap();
        Self {
            directory,
            config_path,
            stopwords_path,
            zip_path,
            trainline_stations_csv,
            country_config_path,
            config,
        }
    }

    /// Returns the configuration of the feed.
    pub(crate) fn feed(&self) -> &FeedConfig {
        &self.config.feeds[0]
    }

    /// Returns the days that the demonstrations build, three days in summer time.
    pub(crate) fn window(&self) -> ValidityWindow {
        ValidityWindow {
            start: NaiveDate::from_ymd_opt(2026, 10, 20).unwrap(),
            days: self.config.validity_window_days,
        }
    }

    /// Returns a database with the rail part of the feed loaded.
    pub(crate) fn load_database(&self) -> WorkDatabase {
        let database = create_feed_database(&self.directory);
        let archive = FeedArchive::open(&self.zip_path).unwrap();
        load_feed(&database, &archive, self.feed(), self.window()).unwrap();
        database
    }

    /// Returns a database with the feed loaded, its stations matched and footpaths computed.
    pub(crate) fn match_database(&self) -> WorkDatabase {
        let database = self.load_database();
        match_stations(
            &database,
            &self.trainline_stations_csv,
            &self.config.station_name_stopwords,
        )
        .unwrap();
        compute_footpaths(&database).unwrap();
        database
    }

    /// Runs the whole pipeline on the feed, in a database that it returns with the outcome.
    pub(crate) fn build(&self) -> (WorkDatabase, PipelineOutcome) {
        let database = WorkDatabase::open(None, &self.directory, false).unwrap();
        let inputs = PipelineInputs {
            feeds: vec![FeedInput {
                config: self.feed(),
                zip_path: self.zip_path.clone(),
                country_config_path: self.country_config_path.clone(),
            }],
            trainline_stations_csv: self.trainline_stations_csv.clone(),
            station_name_stopwords: &self.config.station_name_stopwords,
            night_train_categories: &self.config.night_train_categories,
            window: self.window(),
            bundle_version: 2_026_102_000,
        };
        let outcome = run_pipeline(&database, &inputs).unwrap();
        (database, outcome)
    }
}

#[cfg(test)]
mod tests {
    //! Demonstrations for the fixture feed.

    use crate::feed_testing::{
        FixtureFeed, create_feed_database, create_temporary_directory, write_zip,
    };

    /// The fixture loads the rail part of its feed, without the bus route.
    #[test]
    fn the_fixture_loads_its_rail_routes() {
        let fixture = FixtureFeed::write("fixture");
        let database = fixture.load_database();
        assert_eq!(
            database.count("SELECT count(*) FROM feed_routes").unwrap(),
            2
        );
    }

    /// An empty database has the feed tables, and a ZIP can be written next to it.
    #[test]
    fn a_new_database_has_empty_feed_tables() {
        let directory = create_temporary_directory("empty-fixture");
        write_zip(
            &directory.join("feed.zip"),
            &[("agency.txt", "agency_name\n")],
        );
        let database = create_feed_database(&directory);
        assert_eq!(
            database.count("SELECT count(*) FROM feed_stops").unwrap(),
            0
        );
        assert!(directory.join("feed.zip").exists());
    }
}
