//! Writes `data/fares/commuter_fares.jsonl`, which contains the published adult single fares of
//! North American commuter railways, from the fare files in their GTFS feeds.
//!
//! Run with
//! `cargo run --release -p btt-builder --example commuter_fares -- <feed directory> <output file>`.
//! The feed directory contains the feed ZIPs that a build of the bundle keeps in its cache. The
//! output has one line per operator, with the stations grouped into zones and the fare between
//! each pair of zones.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use btt_builder::database::{WorkDatabase, sql_identifier};
use btt_builder::feed_archive::{FeedArchive, column_or_null};
use btt_builder::load::RAIL_ROUTE_TYPE_FILTER;
use btt_model::GeoCoordinates;
use serde_json::json;

/// How a feed states its fares.
#[derive(Clone, Copy)]
enum FareFiles {
    /// `fare_attributes.txt` and `fare_rules.txt`, with a price per pair of zones.
    ZonePairs,
    /// `fare_leg_rules.txt` with a priority per rule and other prices on weekends.
    Septa,
    /// `fare_leg_rules.txt` with networks, of which the commuter trains use two.
    Mbta,
}

/// An operator whose feed contains fares.
struct FareFeed {
    /// The operator as `operators.toml` names it.
    operator: &'static str,
    /// Name of the feed in the mirror, without `.gtfs.zip`.
    feed: &'static str,
    /// Name of the source for the price note.
    source: &'static str,
    /// The page of the operator with its fares.
    page: &'static str,
    /// ISO code of the currency of the fares.
    currency: &'static str,
    /// How the feed states its fares.
    files: FareFiles,
    /// Whether one ticket covers a change of trains.
    allows_changes: bool,
}

/// The operators in the output, in its order.
const FARE_FEEDS: &[FareFeed] = &[
    FareFeed {
        operator: "go-transit",
        feed: "ca-on_Metrolinx-gotransit",
        source: "GO Transit fares",
        page: "https://www.gotransit.com/en/ways-to-pay/fare-information",
        currency: "CAD",
        files: FareFiles::ZonePairs,
        allows_changes: true,
    },
    FareFeed {
        operator: "mbta",
        feed: "us-ma_MBTA",
        source: "MBTA fares",
        page: "https://www.mbta.com/fares/commuter-rail-fares",
        currency: "USD",
        files: FareFiles::Mbta,
        allows_changes: false,
    },
    FareFeed {
        operator: "septa",
        feed: "us-pa_SEPTA-Rail",
        source: "SEPTA fares",
        page: "https://www.septa.org/fares/",
        currency: "USD",
        files: FareFiles::Septa,
        allows_changes: true,
    },
    FareFeed {
        operator: "metrolink",
        feed: "us-ca_Metrolink",
        source: "Metrolink fares",
        page: "https://metrolinktrains.com/tickets/",
        currency: "USD",
        files: FareFiles::ZonePairs,
        allows_changes: true,
    },
    FareFeed {
        operator: "caltrain",
        feed: "us-ca_Caltrain",
        source: "Caltrain fares",
        page: "https://www.caltrain.com/fares",
        currency: "USD",
        files: FareFiles::ZonePairs,
        allows_changes: true,
    },
    FareFeed {
        operator: "metra",
        feed: "us-il_Metra",
        source: "Metra fares",
        page: "https://metra.com/",
        currency: "USD",
        files: FareFiles::ZonePairs,
        allows_changes: false,
    },
    FareFeed {
        operator: "south-shore-line",
        feed: "us-in_Northern-Indiana-Commuter-Transportation-District",
        source: "South Shore Line fares",
        page: "https://www.mysouthshoreline.com/",
        currency: "USD",
        files: FareFiles::ZonePairs,
        allows_changes: true,
    },
    FareFeed {
        operator: "sunrail",
        feed: "us-fl_sunrail",
        source: "SunRail fares",
        page: "https://sunrail.com/",
        currency: "USD",
        files: FareFiles::ZonePairs,
        allows_changes: true,
    },
    FareFeed {
        operator: "coaster",
        feed: "us-ca_NCTD",
        source: "NCTD fares",
        page: "https://gonctd.com/",
        currency: "USD",
        files: FareFiles::ZonePairs,
        allows_changes: true,
    },
    FareFeed {
        operator: "sounder",
        feed: "us-wa_Sound-Transit",
        source: "Sound Transit fares",
        page: "https://www.soundtransit.org/ride-with-us/how-to-pay/fares",
        currency: "USD",
        files: FareFiles::ZonePairs,
        allows_changes: false,
    },
];

/// One row of a feed file, by column name. An empty field is an empty string.
type Row = HashMap<String, String>;

/// A station with the zones or areas that its platforms are in.
struct Station {
    /// Name of the station in the feed.
    name: String,
    /// Where the station is.
    coordinates: GeoCoordinates,
    /// The zones or fare areas of the platforms.
    zones: BTreeSet<String>,
}

/// The fares of one kind of day, in hundredths of the currency.
struct FareRules {
    /// The fare between two zones.
    by_zones: HashMap<(String, String), u32>,
}

/// A feed that is open for reading.
struct OpenFeed {
    /// The database that reads the CSV files.
    database: WorkDatabase,
    /// The ZIP.
    archive: FeedArchive,
}

impl OpenFeed {
    /// Returns the SQL expression that reads a file of the feed.
    fn table(&self, file_name: &str) -> String {
        let location = self
            .archive
            .csv_location(file_name, &self.database.zip_reading)
            .expect("feed file is readable");
        format!(
            "read_csv({location}, header = true, all_varchar = true, delim = ',', quote = '\"', \
             escape = '\"', null_padding = true, strict_mode = false)"
        )
    }

    /// Returns every row of a file that meets a SQL condition, or no rows when the feed has no
    /// such file.
    fn rows(&self, file_name: &str, condition: &str) -> Vec<Row> {
        if !self.archive.has(file_name) {
            return Vec::new();
        }
        let columns = self.archive.columns(file_name).expect("file has a header");
        let selection: Vec<String> = columns
            .iter()
            .map(|column| format!("coalesce({}, '')", sql_identifier(column)))
            .collect();
        let sql = format!(
            "SELECT {} FROM {} WHERE {condition}",
            selection.join(", "),
            self.table(file_name)
        );
        let mut statement = self.database.connection.prepare(&sql).expect("query");
        let rows = statement
            .query_map([], |row| {
                columns
                    .iter()
                    .enumerate()
                    .map(|(index, column)| Ok((column.clone(), row.get(index)?)))
                    .collect()
            })
            .expect("query runs");
        rows.map(|row| row.expect("row reads")).collect()
    }

    /// Returns the distinct sequences of stops of the rail trips.
    fn stop_patterns(&self) -> Vec<Vec<String>> {
        let sql = format!(
            "SELECT DISTINCT stops FROM (
                 SELECT string_agg(stop_id, '|' ORDER BY CAST(stop_sequence AS INTEGER)) AS stops
                 FROM {}
                 WHERE trip_id IN (SELECT trip_id FROM {} WHERE route_id IN (
                     SELECT route_id FROM {} WHERE {RAIL_ROUTE_TYPE_FILTER}))
                 GROUP BY trip_id)
             ORDER BY stops",
            self.table("stop_times.txt"),
            self.table("trips.txt"),
            self.table("routes.txt"),
        );
        let mut statement = self.database.connection.prepare(&sql).expect("query");
        let patterns = statement
            .query_map([], |row| row.get::<_, String>(0))
            .expect("query runs");
        patterns
            .map(|pattern| {
                let pattern = pattern.expect("row reads");
                pattern.split('|').map(str::to_owned).collect()
            })
            .collect()
    }
}

/// Returns an amount such as `6.75` in hundredths.
fn hundredths(amount: &str) -> u32 {
    let amount: f64 = amount.parse().expect("the price is a number");
    #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let hundredths = (amount * 100.0).round() as u32;
    hundredths
}

/// Reads the fares per pair of zones of the rail routes. Rules without two zones do not apply
/// to a pair of stations, so they are left out.
fn zone_pair_fares(feed: &OpenFeed) -> FareRules {
    let rail_routes: BTreeSet<String> = feed
        .rows("routes.txt", RAIL_ROUTE_TYPE_FILTER)
        .into_iter()
        .map(|mut row| row.remove("route_id").unwrap_or_default())
        .collect();
    let prices: HashMap<String, u32> = feed
        .rows("fare_attributes.txt", "true")
        .iter()
        .map(|row| (row["fare_id"].clone(), hundredths(&row["price"])))
        .collect();
    let mut by_zones = HashMap::new();
    for row in feed.rows("fare_rules.txt", "true") {
        let field = |name: &str| row.get(name).cloned().unwrap_or_default();
        let (route, from, to) = (
            field("route_id"),
            field("origin_id"),
            field("destination_id"),
        );
        if from.is_empty() || to.is_empty() || !(route.is_empty() || rail_routes.contains(&route)) {
            continue;
        }
        let price = prices[&row["fare_id"]];
        let previous = by_zones.insert((from.clone(), to.clone()), price);
        assert!(
            previous.is_none_or(|previous| previous == price),
            "two prices from {from} to {to}"
        );
    }
    FareRules { by_zones }
}

/// Returns the lowest adult price of each fare product.
fn product_prices(feed: &OpenFeed) -> HashMap<String, u32> {
    let mut prices: HashMap<String, u32> = HashMap::new();
    for row in feed.rows("fare_products.txt", "true") {
        // A product without a rider category is for everyone.
        let category = row.get("rider_category_id").map_or("", String::as_str);
        if !category.is_empty() && !category.contains("adult") {
            continue;
        }
        let price = hundredths(&row["amount"]);
        prices
            .entry(row["fare_product_id"].clone())
            .and_modify(|lowest| *lowest = (*lowest).min(price))
            .or_insert(price);
    }
    prices
}

/// Returns the fare between two stations of the MBTA. The commuter trains use the network
/// `commuter_rail`, and only the weekend trains to Cape Cod use `cape_flyer`. A pair with fares
/// in both networks has the fare of the commuter trains.
fn mbta_fare(
    rules: &[Row],
    prices: &HashMap<String, u32>,
    from: &Station,
    to: &Station,
) -> Option<u32> {
    ["commuter_rail", "cape_flyer"].iter().find_map(|network| {
        rules
            .iter()
            .filter(|rule| {
                rule["network_id"] == *network
                    // The rules with a time frame are for days with free travel.
                    && rule["from_timeframe_group_id"].is_empty()
                    && from.zones.contains(&rule["from_area_id"])
                    && to.zones.contains(&rule["to_area_id"])
            })
            .filter_map(|rule| prices.get(&rule["fare_product_id"]).copied())
            .min()
    })
}

/// Returns the fare between two stations of SEPTA on a kind of day, which is `weekday` or
/// `weekend`. The matching rule with the lowest `rule_priority` number applies. A pair without a
/// rule has the fare of a change in Center City, which the transfer rules give.
fn septa_fare(
    rules: &[Row],
    transfers: &[Row],
    prices: &HashMap<String, u32>,
    from: &BTreeSet<String>,
    to: &BTreeSet<String>,
    day: &str,
) -> Option<u32> {
    let rule_between = |from: &BTreeSet<String>, to: &BTreeSet<String>| {
        rules
            .iter()
            .filter(|rule| {
                let timeframe = rule["from_timeframe_group_id"].as_str();
                (timeframe.is_empty() || timeframe == day)
                    && from.contains(&rule["from_area_id"])
                    && to.contains(&rule["to_area_id"])
            })
            .min_by_key(|rule| rule["rule_priority"].parse::<u32>().expect("priority"))
    };
    if let Some(rule) = rule_between(from, to) {
        return prices.get(&rule["fare_product_id"]).copied();
    }
    let center_city = BTreeSet::from(["area_CC".to_owned()]);
    let first = rule_between(from, &center_city)?;
    let second = rule_between(&center_city, to)?;
    transfers
        .iter()
        .find(|transfer| {
            transfer["from_leg_group_id"] == first["leg_group_id"]
                && transfer["to_leg_group_id"] == second["leg_group_id"]
        })
        .and_then(|transfer| prices.get(&transfer["fare_product_id"]).copied())
}

/// The fares between all pairs of stations, with `None` where the feed has no fare.
type FareMatrix = Vec<Vec<Option<u32>>>;

/// Returns the matrix of a fare function over all pairs of stations.
fn matrix(stations: &[Station], fare: impl Fn(&Station, &Station) -> Option<u32>) -> FareMatrix {
    stations
        .iter()
        .map(|from| stations.iter().map(|to| fare(from, to)).collect())
        .collect()
}

/// Returns the median of values with weights, where the values are in ascending order.
fn weighted_median<T: Copy>(values: &[(T, usize)]) -> T {
    let total: usize = values.iter().map(|value| value.1).sum();
    let mut below = 0;
    for &(value, weight) in values {
        below += weight;
        if 2 * below >= total {
            return value;
        }
    }
    values.last().expect("there is a value").0
}

/// Returns the median fare per distance over the pairs of stations with a direct train, as
/// kilometres and hundredths. The distance adds up the straight lines between the stops. A pair
/// counts once for each stop pattern that starts or ends at one of its stations, so the trips to
/// and from the main stations count most. The fares never fall with the distance, because the
/// planner expects that of a price curve.
fn typical_fares(
    stations: &[Station],
    patterns: &[Vec<usize>],
    fares: &FareMatrix,
) -> Vec<(u32, u32)> {
    let mut ends = vec![0; stations.len()];
    let mut distances: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for pattern in patterns {
        for &end in [pattern.first(), pattern.last()].into_iter().flatten() {
            ends[end] += 1;
        }
        for (start, &from) in pattern.iter().enumerate() {
            let mut kilometres = 0.0;
            for pair in pattern[start..].windows(2) {
                kilometres += stations[pair[0]]
                    .coordinates
                    .haversine_distance_meters(stations[pair[1]].coordinates)
                    / 1000.0;
                if pair[1] != from {
                    distances
                        .entry((from, pair[1]))
                        .and_modify(|shortest| *shortest = shortest.min(kilometres))
                        .or_insert(kilometres);
                }
            }
        }
    }
    let mut pairs_with_fare: Vec<(f64, u32, usize)> = distances
        .iter()
        .filter_map(|(&(from, to), &kilometres)| {
            let weight = ends[from] + ends[to];
            (weight > 0).then_some((kilometres, fares[from][to]?, weight))
        })
        .collect();
    pairs_with_fare.sort_by(|left, right| left.0.total_cmp(&right.0));
    // Ten groups of about equal weight follow the steps of the zones closely enough for the
    // planner.
    let group_weight = pairs_with_fare
        .iter()
        .map(|pair| pair.2)
        .sum::<usize>()
        .div_ceil(10)
        .max(1);
    let mut groups: Vec<Vec<(f64, u32, usize)>> = vec![Vec::new()];
    let mut weight_so_far = 0;
    for pair in pairs_with_fare {
        if weight_so_far >= group_weight * groups.len() {
            groups.push(Vec::new());
        }
        weight_so_far += pair.2;
        groups.last_mut().expect("a group").push(pair);
    }
    let mut highest = 0;
    let mut typical: Vec<(u32, u32)> = Vec::new();
    for group in groups.iter().filter(|group| !group.is_empty()) {
        let distances: Vec<(f64, usize)> = group.iter().map(|pair| (pair.0, pair.2)).collect();
        let mut prices: Vec<(u32, usize)> = group.iter().map(|pair| (pair.1, pair.2)).collect();
        prices.sort_unstable();
        highest = highest.max(weighted_median(&prices));
        #[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let kilometres = weighted_median(&distances).round() as u32;
        if typical.last().is_none_or(|last| last.0 < kilometres) {
            typical.push((kilometres, highest));
        }
    }
    typical
}

/// Returns the zone of each station, where a zone contains the stations with the same fares from
/// and to all stations.
fn group_stations(matrices: &[&FareMatrix], station_count: usize) -> Vec<usize> {
    let mut zone_of_fares: HashMap<Vec<Option<u32>>, usize> = HashMap::new();
    (0..station_count)
        .map(|station| {
            let fares: Vec<Option<u32>> = matrices
                .iter()
                .flat_map(|matrix| {
                    let from = matrix[station].iter().copied();
                    from.chain(matrix.iter().map(|row| row[station]))
                })
                .collect();
            let next = zone_of_fares.len();
            *zone_of_fares.entry(fares).or_insert(next)
        })
        .collect()
}

/// The stations that the rail trips of a feed call at.
struct RailStations {
    /// One entry per station.
    stations: Vec<Station>,
    /// The stops of each distinct rail trip, as indices into `stations`.
    patterns: Vec<Vec<usize>>,
}

/// Reads the stations of the rail trips and the zones and fare areas they are in.
fn read_stations(feed: &OpenFeed) -> RailStations {
    let mut areas: HashMap<String, BTreeSet<String>> = HashMap::new();
    for row in feed.rows("stop_areas.txt", "true") {
        areas
            .entry(row["stop_id"].clone())
            .or_default()
            .insert(row["area_id"].clone());
    }
    let stop_patterns = feed.stop_patterns();
    let used: BTreeSet<&String> = stop_patterns.iter().flatten().collect();
    let stops: HashMap<String, Row> = feed
        .rows("stops.txt", "true")
        .into_iter()
        .map(|row| (row["stop_id"].clone(), row))
        .collect();

    // The platforms of a station count as one station, at the position of the station.
    let mut stations: Vec<Station> = Vec::new();
    let mut index_of_station: HashMap<String, usize> = HashMap::new();
    let mut station_of_stop: HashMap<String, usize> = HashMap::new();
    for stop_id in used {
        let stop = &stops[stop_id];
        let parent = stop
            .get("parent_station")
            .filter(|parent| stops.contains_key(*parent))
            .unwrap_or(stop_id);
        let index = *index_of_station.entry(parent.clone()).or_insert_with(|| {
            let station = &stops[parent];
            let degrees = |name: &str| station[name].trim().parse().expect("position");
            stations.push(Station {
                name: station["stop_name"].trim().to_owned(),
                coordinates: GeoCoordinates::from_degrees(degrees("stop_lat"), degrees("stop_lon"))
                    .expect("position is on the earth"),
                zones: BTreeSet::new(),
            });
            stations.len() - 1
        });
        let zones = &mut stations[index].zones;
        zones.extend(stop.get("zone_id").filter(|zone| !zone.is_empty()).cloned());
        zones.extend(areas.get(stop_id).into_iter().flatten().cloned());
        zones.extend(areas.get(parent).into_iter().flatten().cloned());
        station_of_stop.insert(stop_id.clone(), index);
    }

    let patterns = stop_patterns
        .iter()
        .map(|pattern| pattern.iter().map(|stop| station_of_stop[stop]).collect())
        .collect();
    RailStations { stations, patterns }
}

/// Returns the fares between all stations, and the weekend fares where they differ.
fn read_fares(
    feed: &OpenFeed,
    files: FareFiles,
    stations: &[Station],
) -> (FareMatrix, Option<FareMatrix>) {
    match files {
        FareFiles::ZonePairs => {
            let rules = zone_pair_fares(feed);
            let fare = |from: &Station, to: &Station| {
                from.zones
                    .iter()
                    .flat_map(|from| to.zones.iter().map(move |to| (from.clone(), to.clone())))
                    .filter_map(|pair| rules.by_zones.get(&pair).copied())
                    .min()
            };
            (matrix(stations, fare), None)
        }
        FareFiles::Mbta => {
            let prices = product_prices(feed);
            let rules = feed.rows(
                "fare_leg_rules.txt",
                "network_id IN ('commuter_rail', 'cape_flyer')",
            );
            let fare = |from: &Station, to: &Station| mbta_fare(&rules, &prices, from, to);
            (matrix(stations, fare), None)
        }
        FareFiles::Septa => {
            let prices = product_prices(feed);
            let rules = feed.rows("fare_leg_rules.txt", "true");
            let transfers = feed.rows("fare_transfer_rules.txt", "true");
            let on = |day: &str| {
                matrix(stations, |from, to| {
                    septa_fare(&rules, &transfers, &prices, &from.zones, &to.zones, day)
                })
            };
            (on("weekday"), Some(on("weekend")))
        }
    }
}

/// Returns the first day of the feed, which is the date its fares are from, when the feed
/// states it.
fn feed_start_date(feed: &OpenFeed) -> Option<String> {
    let columns = feed.archive.columns("feed_info.txt").ok()?;
    let column = column_or_null(&columns, "feed_start_date");
    let sql = format!("SELECT {column} FROM {}", feed.table("feed_info.txt"));
    let date: Option<String> = feed
        .database
        .connection
        .query_row(&sql, [], |row| row.get(0))
        .ok()?;
    let date = date?;
    Some(format!("{}-{}-{}", &date[..4], &date[4..6], &date[6..8]))
}

/// Reads the fares of one operator and returns its line of the output.
fn operator_line(directory: &Path, entry: &FareFeed) -> String {
    let feed_path = directory.join(format!("{}.gtfs.zip", entry.feed));
    let work_directory =
        std::env::temp_dir().join(format!("commuter-fares-{}", std::process::id()));
    std::fs::create_dir_all(&work_directory).expect("work directory is writable");
    let feed = OpenFeed {
        database: WorkDatabase::open(None, &work_directory, true).expect("DuckDB opens"),
        archive: FeedArchive::open(&feed_path).expect("feed opens"),
    };

    let RailStations { stations, patterns } = read_stations(&feed);
    let (fares, weekend_fares) = read_fares(&feed, entry.files, &stations);
    let typical = typical_fares(&stations, &patterns, &fares);
    let matrices: Vec<&FareMatrix> = std::iter::once(&fares).chain(&weekend_fares).collect();
    let zones = group_stations(&matrices, stations.len());
    // The first station of a zone stands for all of them.
    let zone_count = zones.iter().max().map_or(0, |last| last + 1);
    let representatives: Vec<usize> = (0..zone_count)
        .map(|zone| zones.iter().position(|&of| of == zone).expect("zone"))
        .collect();
    let by_zone = |matrix: &FareMatrix| -> FareMatrix {
        representatives
            .iter()
            .map(|&from| representatives.iter().map(|&to| matrix[from][to]).collect())
            .collect()
    };

    let as_of = feed_start_date(&feed);
    let _ = std::fs::remove_dir_all(&work_directory);

    let mut line = json!({
        "operator": entry.operator,
        "currency": entry.currency,
        "source": entry.source,
        "page": entry.page,
        "as_of": as_of,
        "allows_changes": entry.allows_changes,
        "stations": stations.iter().zip(&zones).map(|(station, zone)| json!({
            "name": station.name,
            "latitude": station.coordinates.latitude.degrees(),
            "longitude": station.coordinates.longitude.degrees(),
            "zone": zone,
        })).collect::<Vec<_>>(),
        "fares": by_zone(&fares),
        "typical_fares": typical,
    });
    if let Some(weekend_fares) = &weekend_fares {
        line["weekend_fares"] = json!(by_zone(weekend_fares));
    }
    eprintln!(
        "{}: {} stations, {zone_count} zones, typical fares {typical:?}",
        entry.operator,
        stations.len()
    );
    line.to_string()
}

fn main() {
    let mut arguments = std::env::args().skip(1).map(PathBuf::from);
    let directory = arguments.next().expect("pass the feed directory");
    let output_path = arguments.next().expect("pass the output file");
    let mut output = String::new();
    for entry in FARE_FEEDS {
        writeln!(output, "{}", operator_line(&directory, entry)).expect("text grows");
    }
    std::fs::write(&output_path, output).expect("output file is writable");
}
