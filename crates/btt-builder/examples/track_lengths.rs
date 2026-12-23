//! Adds track lengths to an existing bundle, without a run of the whole pipeline.
//!
//! Run with `cargo run --release -p btt-builder --example track_lengths -- <bundle> <new bundle>`.
//! The extracts are those of `data/builder.toml`, and the cached tracks are in `build-cache`.

use std::path::Path;

use btt_builder::config::BuilderConfig;
use btt_builder::download::Downloader;
use btt_builder::rail_network::RailNetwork;
use btt_builder::track_matching::{TrackGraph, measure_track_lengths};
use btt_timetable::LoadedTimetableBundle;
use chrono::Utc;

fn main() {
    let mut arguments = std::env::args().skip(1);
    let bundle_path = arguments.next().expect("pass the bundle");
    let output_path = arguments.next().expect("pass the path of the new bundle");
    let config = BuilderConfig::read(
        Path::new("data/builder.toml"),
        Path::new("data/station_name_stopwords.toml"),
    )
    .expect("the configuration is valid");
    let cache_directory = Path::new("build-cache/feeds");
    let downloader =
        Downloader::new(cache_directory.to_owned()).expect("the cache directory is writable");
    let network = RailNetwork::fetch(
        &downloader,
        &config.rail_extract_urls,
        cache_directory,
        Utc::now().date_naive(),
    )
    .expect("the extracts can be read");
    let bundle = LoadedTimetableBundle::open(Path::new(&bundle_path))
        .and_then(|bundle| bundle.to_bundle())
        .expect("the bundle opens");
    let (track_lengths, report) = measure_track_lengths(&bundle, &TrackGraph::new(&network));
    println!("{report:?}");
    LoadedTimetableBundle::write_bundle(&bundle, &track_lengths, Path::new(&output_path))
        .expect("the new bundle can be written");
}
