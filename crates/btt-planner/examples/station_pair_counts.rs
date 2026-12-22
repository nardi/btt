//! Counts the station pairs that each operator connects without a change, as the size of a table
//! that would hold every fixed fare.
//!
//! Run with `cargo run --release -p btt-planner --example station_pair_counts -- <bundle>`. The
//! output is a CSV table with one row per operator and category. The example
//! `fixed_fare_models` of `btt-fares` reads it.

use std::sync::Arc;

use btt_geo::TimeZoneFinder;
use btt_planner::{NoPrice, TimetableBundleRouter};

fn main() {
    let bundle_path = std::env::args().nth(1).expect("pass the bundle");
    let router = TimetableBundleRouter::open(
        bundle_path.as_ref(),
        Arc::new(TimeZoneFinder::new()),
        NoPrice,
    )
    .expect("the bundle opens");
    println!("operator,category,pairs,neighbouring_pairs,departures");
    for count in router.station_pair_counts() {
        println!(
            "{},{},{},{},{}",
            count.operator.replace(',', " "),
            count.category.replace(',', " "),
            count.pairs,
            count.neighbouring_pairs,
            count.departures
        );
    }
}
