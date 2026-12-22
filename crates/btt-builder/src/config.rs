//! The builder configuration, parsed and checked before any download starts.

use std::path::Path;

use regex::Regex;
use serde::Deserialize;
use thiserror::Error;

/// Errors from reading the configuration.
#[derive(Debug, Error)]
pub enum ConfigError {
    /// The file could not be read.
    #[error("could not read {path}: {source}")]
    Read {
        /// The file.
        path: String,
        /// Why reading failed.
        source: std::io::Error,
    },
    /// The file is not valid TOML or does not match the expected layout.
    #[error("invalid configuration: {0}")]
    Parse(#[from] toml::de::Error),
    /// A regular expression does not compile.
    #[error("invalid pattern in feed {feed}: {source}")]
    Pattern {
        /// The feed whose pattern failed.
        feed: String,
        /// Why the pattern failed.
        source: regex::Error,
    },
    /// A category pattern has no `category` group.
    #[error("the category pattern of feed {0} has no `category` group")]
    MissingCategoryGroup(String),
    /// A station code pattern has no single capture group.
    #[error("the station code pattern of feed {0} needs exactly one capture group")]
    StationCodeGroupCount(String),
    /// A feed takes the station key from the stop name and from a pattern over the stop ID.
    #[error("feed {0} has both `station_key = \"stop_name\"` and a `station_key_pattern`")]
    TwoStationKeyRules(String),
    /// A train label pattern has no `number` group.
    #[error("the train label pattern of feed {0} has no `number` group")]
    MissingNumberGroup(String),
    /// The agency pattern or a category pattern of a vagonWEB rule does not compile.
    #[error("invalid pattern in the vagonWEB rule for agency {agency}: {source}")]
    LayoutRulePattern {
        /// The agency pattern of the rule.
        agency: String,
        /// Why the pattern failed.
        source: regex::Error,
    },
    /// A line of the vagonWEB train dictionary cannot be read.
    #[error("line {line} of the vagonWEB train dictionary is malformed: {reason}")]
    TrainDictionary {
        /// Line number, counting from 1.
        line: usize,
        /// What is wrong with the line.
        reason: &'static str,
    },
    /// A `station` table has fewer stations than its purpose needs.
    #[error("A station correction needs two stations, or one station and a name or time zone.")]
    IncompleteStationCorrection,
    /// The configuration refers to a feed that it does not list.
    #[error("a station rule names the feed {0}, which the configuration does not list")]
    UnknownFeed(String),
    /// The validity window is empty or too long.
    #[error("validity_window_days must be between 1 and 128, not {0}")]
    InvalidValidityWindow(u16),
}

/// The whole configuration.
#[derive(Debug)]
pub struct BuilderConfig {
    /// Length of the bundle's validity window, starting on the build date.
    pub validity_window_days: u16,
    /// Feeds to build from.
    pub feeds: Vec<FeedConfig>,
    /// Words stripped from station names before comparing them, such as "hbf".
    pub station_name_stopwords: Vec<String>,
    /// Train categories that stand for trains with couchettes or sleepers, such as "NJ",
    /// compared without regard to case.
    pub night_train_categories: Vec<String>,
    /// Addresses of the OpenStreetMap extracts, in PBF format, that contain the rail tracks for
    /// the track lengths. Empty for a bundle without track lengths.
    pub rail_extract_urls: Vec<String>,
    /// Corrections to the stations that the feeds give.
    pub station_rules: StationRules,
}

/// Corrections to the stations that the feeds give, for stations that the automatic matching
/// does not join, name or separate correctly.
#[derive(Debug, Default)]
pub struct StationRules {
    /// Stations that become one station or get other details.
    pub corrections: Vec<StationCorrection>,
    /// Pairs of stations that get no footpath, because no traveller can walk between them.
    pub separate_pairs: Vec<[FeedStationReference; 2]>,
}

/// Details of one bundle station. Its feed stations become one station, however far apart they
/// are.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StationCorrection {
    /// The name of the bundle station. Without it, the station gets its name in the same way as
    /// every other station.
    pub name: Option<String>,
    /// The time zone of the bundle station. The planner reads the country of a station from its
    /// time zone, so a feed that gives an American zone to a Canadian station needs a correction.
    pub time_zone: Option<String>,
    /// The feed stations.
    pub stations: Vec<FeedStationReference>,
}

/// A station of a feed. A reference to a station that the feed does not have has no effect,
/// because feeds change from week to week.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FeedStationReference {
    /// The mirror name of the feed.
    pub feed: String,
    /// The station key, which the `StationKeyRule` of the feed defines.
    pub key: String,
}

/// Whether a build can go on without a feed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedRequirement {
    /// A failed download stops the build.
    #[default]
    Required,
    /// A failed download leaves the feed out of the bundle, with a warning in the log.
    Optional,
}

/// How to read one feed.
#[derive(Debug)]
pub struct FeedConfig {
    /// Name of the feed on the Transitous mirror, such as `at_Railway-Current-Reference-Data-2026`.
    /// The part before the first underscore is the country file of the Transitous feed
    /// configuration, the rest is the source name in it.
    pub mirror_name: String,
    /// Whether the build stops when the feed cannot be downloaded.
    pub requirement: FeedRequirement,
    /// How to find the station a stop belongs to.
    pub station_key: StationKeyRule,
    /// Name of a key scheme that several feeds share, such as `dhid`. Feeds with the same
    /// namespace treat equal station keys as the same station, even when neither matches a
    /// Trainline station.
    pub station_key_namespace: Option<String>,
    /// Which official station code the stops carry.
    pub station_code: FeedStationCodeScheme,
    /// Pattern with one capture group that picks the station code out of the stop ID, in place
    /// of the scheme's own rule. Only for the schemes that read a code from the stop ID.
    pub station_code_pattern: Option<String>,
    /// Digits put before the code that the pattern picks, such as the country code `54` that
    /// Czech stop IDs leave out.
    pub station_code_prefix: String,
    /// Station keys that stand for no real station, such as a marker of a border crossing. Trains
    /// have no stop there in the bundle.
    pub excluded_station_keys: Vec<String>,
    /// Pattern of the part of a stop name that says nothing about the place, such as
    /// " Amtrak Station" at the end. The builder removes it from the name.
    pub station_name_noise_pattern: Option<String>,
    /// How the feed writes the names of its stops.
    pub station_name_case: StationNameCase,
    /// How to read category and number of a train.
    pub train_label: TrainLabelRule,
    /// Picks further trains with couchettes or sleepers, for a feed whose categories do not tell
    /// them apart. `BuilderConfig::night_train_categories` applies to every feed.
    pub night_train_pattern: Option<NightTrainPattern>,
    /// Format of the feed file.
    pub format: FeedFormat,
    /// Where to download the feed when it isn't on the Transitous mirror, which only serves
    /// GTFS.
    pub source_url: Option<String>,
    /// Readable names of the brands a NeTEx feed puts on its journeys, such as `TGV INOUI` for
    /// `OUI`. A brand without a name here shows as its code.
    pub netex_brand_names: std::collections::BTreeMap<String, String>,
    /// SPDX identifier or name of the license of the feed. Used only when the Transitous feed
    /// configuration lists no license for the feed.
    pub license: Option<String>,
    /// Where the license of the feed is published. Used together with `license`.
    pub license_url: Option<String>,
}

/// Format of a feed file.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeedFormat {
    /// A GTFS ZIP.
    #[default]
    Gtfs,
    /// A ZIP with one NeTEx XML file in the Italian profile.
    Netex,
}

impl FeedConfig {
    /// Returns the country part of the mirror name, such as `at`.
    pub fn country(&self) -> &str {
        self.mirror_name
            .split_once('_')
            .map_or("", |(country, _)| country)
    }

    /// Returns the source name part of the mirror name.
    pub fn source_name(&self) -> &str {
        self.mirror_name
            .split_once('_')
            .map_or(self.mirror_name.as_str(), |(_, name)| name)
    }
}

/// How to find the station a stop belongs to.
#[derive(Debug)]
pub enum StationKeyRule {
    /// Use `parent_station`, or the stop itself when it has none.
    ParentStation,
    /// Take the first capture group of a pattern over the stop ID, and fall back to
    /// `parent_station`. DHID-style IDs such as `de:05315:11201:7:71` need this, because their
    /// platforms often have no parent.
    StopIdPattern(String),
    /// Use the name of the stop, without the part that `station_name_noise_pattern` matches. For
    /// feeds that list each platform as a separate stop and have no parent stations. Every
    /// station of the feed must have a unique name.
    StopName,
}

/// How a feed writes the names of its stops.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StationNameCase {
    /// The names have the case that a reader expects.
    #[default]
    Mixed,
    /// The names consist of capitals. The builder keeps the first letter of each word and
    /// changes the other letters to lowercase.
    Capitals,
}

/// How a feed's stops carry an official station code, if at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeedStationCodeScheme {
    /// The stops carry no code the Trainline dataset knows.
    NoStationCodes,
    /// The stop ID starts with a seven-digit UIC station code.
    UicInStopId,
    /// The stop ID starts with an EVA number, as used by DB.
    EvaInStopId,
    /// The stop ID ends with an eight-digit UIC code with its check digit, as SNCF uses.
    Uic8InStopId,
    /// The parent station, or the stop itself when it has none, is a Norwegian stop place ID such
    /// as `NSR:StopPlace:337`, which the Trainline dataset lists as `NSR|StopPlace|337`.
    EnturStopPlace,
    /// A NeTEx stop place's private code holds the country code, two zeros and the five-digit
    /// station number, as Trenitalia's 830001700 for UIC 8301700.
    UicInPrivateCode,
}

/// A GTFS field that can hold the category or number of a train.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrainLabelField {
    /// `trips.txt` `trip_short_name`.
    TripShortName,
    /// `trips.txt` `trip_headsign`, which some feeds fill with the train number.
    TripHeadsign,
    /// `trips.txt` `trip_id`, which some feeds build from the train number.
    TripId,
    /// `trips.txt` `block_id`, which NJ Transit fills with the train number.
    BlockId,
    /// `routes.txt` `route_short_name`.
    RouteShortName,
    /// `routes.txt` `route_id`, which Trenitalia France sets to the train number.
    RouteId,
    /// `routes.txt` `route_long_name`, which some feeds fill with the train, such as
    /// `IC 935 SAVARIA`.
    RouteLongName,
    /// `routes.txt` `route_desc`, which some feeds fill with the product, such as "IC".
    RouteDesc,
    /// A product name derived from `routes.txt` `route_type`, such as "ICE" for 101.
    RouteType,
    /// `agency.txt` `agency_name` of the trip's route.
    AgencyName,
    /// The `stop_id` of the trip's first stop, which some feeds build from the product.
    FirstStopId,
}

/// The feeds in which a train number names the same train.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrainNumberScope {
    /// Railways in several feeds agree on the numbers, so equal numbers at the same station and
    /// time are one train. The numbers of cross-border trains in Europe work like this.
    #[default]
    AllFeeds,
    /// The railway gives out its numbers alone, and another railway can use them for other
    /// trains. The trips do not merge with or join trips by number.
    ThisFeed,
}

/// How to read category and number of a train from a trip.
#[derive(Debug)]
pub struct TrainLabelRule {
    /// Field the pattern reads.
    pub field: TrainLabelField,
    /// Field the pattern reads when the first one does not match it, such as the short name of a
    /// route whose long name is empty.
    pub fallback_field: Option<TrainLabelField>,
    /// Whether the number is the name of a line shared by many trips instead of a train number.
    /// Such trips don't merge with copies in other feeds or join across borders by number.
    pub number_is_line: bool,
    /// The feeds in which the train number names the same train.
    pub number_scope: TrainNumberScope,
    /// Pattern with a `number` group and an optional `category` group.
    pub pattern: Regex,
    /// Field that holds the category when the pattern has no `category` group or it does not
    /// match.
    pub category_field: TrainLabelField,
    /// Pattern with a `category` group that picks the category out of `category_field`. The
    /// whole field is the category without it, or when it does not match.
    pub category_pattern: Option<Regex>,
}

/// Picks the trains with couchettes or sleepers in one feed.
#[derive(Debug)]
pub struct NightTrainPattern {
    /// Field the pattern reads.
    pub field: TrainLabelField,
    /// Pattern that matches the field of a train with couchettes or sleepers.
    pub pattern: Regex,
}

/// The configuration file as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct BuilderConfigFile {
    validity_window_days: u16,
    #[serde(default)]
    night_train_categories: Vec<String>,
    #[serde(default)]
    rail_extract_urls: Vec<String>,
    feed: Vec<FeedConfigFile>,
    #[serde(default)]
    station: Vec<StationCorrection>,
    #[serde(default)]
    separate_stations: Vec<SeparateStationsFile>,
}

/// Two stations without a footpath between them.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SeparateStationsFile {
    stations: [FeedStationReference; 2],
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FeedConfigFile {
    mirror_name: String,
    #[serde(default)]
    requirement: FeedRequirement,
    #[serde(default)]
    station_key: StationKeyFile,
    station_key_pattern: Option<String>,
    station_key_namespace: Option<String>,
    #[serde(default)]
    station_code: StationCodeFile,
    station_code_pattern: Option<String>,
    #[serde(default)]
    station_code_prefix: String,
    #[serde(default)]
    excluded_station_keys: Vec<String>,
    station_name_noise_pattern: Option<String>,
    #[serde(default)]
    station_name_case: StationNameCase,
    train_label: TrainLabelFile,
    night_train: Option<NightTrainFile>,
    #[serde(default)]
    format: FeedFormat,
    source_url: Option<String>,
    #[serde(default)]
    netex_brand_names: std::collections::BTreeMap<String, String>,
    license: Option<String>,
    license_url: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StationKeyFile {
    #[default]
    ParentStation,
    StopName,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum StationCodeFile {
    #[default]
    None,
    UicInStopId,
    EvaInStopId,
    Uic8InStopId,
    /// The parent station, or the stop itself when it has none, is a Norwegian stop place ID such
    /// as `NSR:StopPlace:337`, which the Trainline dataset lists as `NSR|StopPlace|337`.
    EnturStopPlace,
    UicInPrivateCode,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrainLabelFile {
    field: TrainLabelField,
    fallback_field: Option<TrainLabelField>,
    #[serde(default)]
    number_is_line: bool,
    #[serde(default)]
    number_scope: TrainNumberScope,
    pattern: String,
    category_field: TrainLabelField,
    category_pattern: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct NightTrainFile {
    field: TrainLabelField,
    pattern: String,
}

/// The stopword file as written.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct StopwordFile {
    stopwords: Vec<String>,
}

impl BuilderConfig {
    /// Reads and checks the configuration and the stopword list.
    ///
    /// # Errors
    ///
    /// Returns an error when a file cannot be read, does not parse, or holds an invalid
    /// pattern or window.
    pub fn read(config_path: &Path, stopwords_path: &Path) -> Result<Self, ConfigError> {
        let file: BuilderConfigFile = toml::from_str(&read_text(config_path)?)?;
        let stopwords: StopwordFile = toml::from_str(&read_text(stopwords_path)?)?;
        if file.validity_window_days == 0 || file.validity_window_days > 128 {
            return Err(ConfigError::InvalidValidityWindow(
                file.validity_window_days,
            ));
        }
        let feeds = file
            .feed
            .into_iter()
            .map(FeedConfig::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        let station_rules = StationRules {
            corrections: file.station,
            separate_pairs: file
                .separate_stations
                .into_iter()
                .map(|separate| separate.stations)
                .collect(),
        };
        station_rules.check(&feeds)?;
        Ok(Self {
            validity_window_days: file.validity_window_days,
            feeds,
            station_name_stopwords: stopwords.stopwords,
            night_train_categories: file.night_train_categories,
            rail_extract_urls: file.rail_extract_urls,
            station_rules,
        })
    }
}

impl StationRules {
    /// Checks that every correction has an effect and that every rule names a feed of the
    /// configuration.
    fn check(&self, feeds: &[FeedConfig]) -> Result<(), ConfigError> {
        for correction in &self.corrections {
            let has_details = correction.name.is_some() || correction.time_zone.is_some();
            let least_stations = if has_details { 1 } else { 2 };
            if correction.stations.len() < least_stations {
                return Err(ConfigError::IncompleteStationCorrection);
            }
        }
        let corrected_stations = self
            .corrections
            .iter()
            .flat_map(|correction| &correction.stations);
        let unknown = corrected_stations
            .chain(self.separate_pairs.iter().flatten())
            .find(|station| !feeds.iter().any(|feed| feed.mirror_name == station.feed));
        match unknown {
            Some(station) => Err(ConfigError::UnknownFeed(station.feed.clone())),
            None => Ok(()),
        }
    }
}

impl TryFrom<FeedConfigFile> for FeedConfig {
    type Error = ConfigError;

    fn try_from(file: FeedConfigFile) -> Result<Self, ConfigError> {
        let pattern_error = |source| ConfigError::Pattern {
            feed: file.mirror_name.clone(),
            source,
        };
        let station_key = match (file.station_key, file.station_key_pattern) {
            (StationKeyFile::StopName, Some(_)) => {
                return Err(ConfigError::TwoStationKeyRules(file.mirror_name));
            }
            (StationKeyFile::StopName, None) => StationKeyRule::StopName,
            (StationKeyFile::ParentStation, Some(pattern)) => {
                // DuckDB checks the pattern again with RE2, which accepts the same syntax for
                // the simple patterns station keys need.
                Regex::new(&pattern).map_err(pattern_error)?;
                StationKeyRule::StopIdPattern(pattern)
            }
            (StationKeyFile::ParentStation, None) => StationKeyRule::ParentStation,
        };
        let station_code_pattern = match file.station_code_pattern {
            Some(pattern) => {
                let compiled = Regex::new(&pattern).map_err(pattern_error)?;
                // The capture count includes the whole match, so one group makes two.
                if compiled.captures_len() != 2 {
                    return Err(ConfigError::StationCodeGroupCount(file.mirror_name));
                }
                Some(pattern)
            }
            None => None,
        };
        let pattern = Regex::new(&file.train_label.pattern).map_err(pattern_error)?;
        if !pattern
            .capture_names()
            .flatten()
            .any(|name| name == "number")
        {
            return Err(ConfigError::MissingNumberGroup(file.mirror_name));
        }
        let category_pattern = match &file.train_label.category_pattern {
            Some(text) => {
                let category_pattern = Regex::new(text).map_err(pattern_error)?;
                if !category_pattern
                    .capture_names()
                    .flatten()
                    .any(|name| name == "category")
                {
                    return Err(ConfigError::MissingCategoryGroup(file.mirror_name));
                }
                Some(category_pattern)
            }
            None => None,
        };
        if let Some(pattern) = &file.station_name_noise_pattern {
            // DuckDB checks the pattern again, as it does for the station keys.
            Regex::new(pattern).map_err(pattern_error)?;
        }
        let night_train_pattern = match file.night_train {
            Some(night_train) => Some(NightTrainPattern {
                field: night_train.field,
                pattern: Regex::new(&night_train.pattern).map_err(pattern_error)?,
            }),
            None => None,
        };
        Ok(Self {
            requirement: file.requirement,
            excluded_station_keys: file.excluded_station_keys,
            station_name_noise_pattern: file.station_name_noise_pattern,
            station_name_case: file.station_name_case,
            night_train_pattern,
            station_key,
            station_key_namespace: file.station_key_namespace,
            station_code_pattern,
            station_code_prefix: file.station_code_prefix,
            station_code: match file.station_code {
                StationCodeFile::None => FeedStationCodeScheme::NoStationCodes,
                StationCodeFile::UicInStopId => FeedStationCodeScheme::UicInStopId,
                StationCodeFile::EvaInStopId => FeedStationCodeScheme::EvaInStopId,
                StationCodeFile::Uic8InStopId => FeedStationCodeScheme::Uic8InStopId,
                StationCodeFile::EnturStopPlace => FeedStationCodeScheme::EnturStopPlace,
                StationCodeFile::UicInPrivateCode => FeedStationCodeScheme::UicInPrivateCode,
            },
            train_label: TrainLabelRule {
                field: file.train_label.field,
                fallback_field: file.train_label.fallback_field,
                number_is_line: file.train_label.number_is_line,
                number_scope: file.train_label.number_scope,
                pattern,
                category_field: file.train_label.category_field,
                category_pattern,
            },
            format: file.format,
            source_url: file.source_url,
            netex_brand_names: file.netex_brand_names,
            license: file.license,
            license_url: file.license_url,
            mirror_name: file.mirror_name,
        })
    }
}

/// Reads a text file, naming it in the error.
fn read_text(path: &Path) -> Result<String, ConfigError> {
    std::fs::read_to_string(path).map_err(|source| ConfigError::Read {
        path: path.display().to_string(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(toml_text: &str) -> Result<FeedConfig, ConfigError> {
        let file: FeedConfigFile = toml::from_str(toml_text).unwrap();
        FeedConfig::try_from(file)
    }

    #[test]
    fn reads_a_feed_with_a_station_key_pattern() {
        let feed = feed(
            r#"
            mirror_name = "de_DELFI"
            station_key_pattern = '^(de:\d+:\d+)'
            [train_label]
            field = "trip_short_name"
            pattern = '^0*(?<number>\d+)$'
            category_field = "route_short_name"
            "#,
        )
        .unwrap();
        assert_eq!((feed.country(), feed.source_name()), ("de", "DELFI"));
        assert!(matches!(feed.station_key, StationKeyRule::StopIdPattern(_)));
        assert_eq!(feed.station_code, FeedStationCodeScheme::NoStationCodes);
    }

    #[test]
    fn reads_a_license_for_a_feed() {
        let feed = feed(
            r#"
            mirror_name = "se_Trafiklab"
            license = "CC0-1.0"
            license_url = "https://example.org/license"
            [train_label]
            field = "trip_short_name"
            pattern = '^(?<number>\d+)$'
            category_field = "agency_name"
            "#,
        )
        .unwrap();
        assert_eq!(feed.license.as_deref(), Some("CC0-1.0"));
        assert_eq!(
            feed.license_url.as_deref(),
            Some("https://example.org/license")
        );
    }

    #[test]
    fn a_feed_is_required_unless_the_configuration_says_otherwise() {
        let label = r#"
            [train_label]
            field = "trip_short_name"
            pattern = '^(?<number>\d+)$'
            category_field = "agency_name"
            "#;
        let required = feed(&format!("mirror_name = \"us_Amtrak\"\n{label}")).unwrap();
        assert_eq!(required.requirement, FeedRequirement::Required);
        let optional = feed(&format!(
            "mirror_name = \"us_Amtrak\"\nrequirement = \"optional\"\n{label}"
        ))
        .unwrap();
        assert_eq!(optional.requirement, FeedRequirement::Optional);
    }

    #[test]
    fn rejects_station_rules_without_effect() {
        let reference = |feed: &str| FeedStationReference {
            feed: feed.to_owned(),
            key: "1".to_owned(),
        };
        let correction = |name: Option<&str>, stations| StationRules {
            corrections: vec![StationCorrection {
                time_zone: None,
                name: name.map(str::to_owned),
                stations,
            }],
            separate_pairs: Vec::new(),
        };
        assert!(matches!(
            correction(None, vec![reference("us_Amtrak")]).check(&[]),
            Err(ConfigError::IncompleteStationCorrection)
        ));
        assert!(matches!(
            correction(Some("Union Station"), vec![reference("us_Amtrak")]).check(&[]),
            Err(ConfigError::UnknownFeed(feed)) if feed == "us_Amtrak"
        ));
    }

    #[test]
    fn rejects_a_label_pattern_without_number_group() {
        let result = feed(
            r#"
            mirror_name = "nl_OpenOV"
            [train_label]
            field = "trip_short_name"
            pattern = '^\d+$'
            category_field = "route_short_name"
            "#,
        );
        assert!(matches!(result, Err(ConfigError::MissingNumberGroup(_))));
    }

    #[test]
    fn reads_a_station_code_pattern_with_a_prefix() {
        let feed = feed(
            r#"
            mirror_name = "cz_CZPTT"
            station_code = "uic_in_stop_id"
            station_code_pattern = '^czptt:stop:CZ:(\d{5})'
            station_code_prefix = "54"
            [train_label]
            field = "trip_short_name"
            pattern = '^(?<number>\d+)$'
            category_field = "route_short_name"
            "#,
        )
        .unwrap();
        assert_eq!(feed.station_code, FeedStationCodeScheme::UicInStopId);
        assert_eq!(feed.station_code_prefix, "54");
    }

    #[test]
    fn rejects_a_station_code_pattern_without_one_group() {
        let result = feed(
            r#"
            mirror_name = "cz_CZPTT"
            station_code = "uic_in_stop_id"
            station_code_pattern = '^czptt:stop:CZ:\d{5}'
            [train_label]
            field = "trip_short_name"
            pattern = '^(?<number>\d+)$'
            category_field = "route_short_name"
            "#,
        );
        assert!(matches!(result, Err(ConfigError::StationCodeGroupCount(_))));
    }
}
