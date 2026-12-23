//! Writes a bundle with two stations and one daily train, for tests of the complete app.
//!
//! The manifest entry goes beside the bundle, with the extension `json`. It has no address, size
//! and checksum, because the bundle is not compressed.
//!
//! Run with `cargo run -p btt-timetable --example small_bundle -- <bundle>`.

use std::path::PathBuf;

use btt_model::GeoCoordinates;
use btt_timetable::format::BUNDLE_FORMAT_VERSION;
use btt_timetable::manifest::{MINIMUM_APP_VERSION, ManifestEntry, last_valid_day};
use btt_timetable::{
    BundleBuilder, LoadedTimetableBundle, ServiceDayBitset, StationInput, TrackLengths,
    TrainLabelInput, TripInput, TripStopInput,
};
use chrono::{Days, Utc};

/// The number of days in the bundle.
const VALIDITY_DAYS: u16 = 60;

fn main() {
    let path = PathBuf::from(std::env::args().nth(1).expect("Pass the bundle path."));
    let validity_start = Utc::now().date_naive() - Days::new(1);
    let version = 1;
    let mut builder =
        BundleBuilder::new(validity_start, VALIDITY_DAYS, version).expect("The window is valid.");
    let [zurich, milan] = [
        ("Zurich HB", 47.378, 8.540, "Europe/Zurich"),
        ("Milano Centrale", 45.486, 9.204, "Europe/Rome"),
    ]
    .map(|(name, latitude, longitude, time_zone)| {
        let coordinates =
            GeoCoordinates::from_degrees(latitude, longitude).expect("The location is valid.");
        builder
            .add_station(StationInput {
                name: name.to_owned(),
                coordinates,
                time_zone: time_zone.to_owned(),
                trainline_station_id: None,
            })
            .expect("The bundle has space.")
    });
    let mut service_days = ServiceDayBitset::default();
    (0..VALIDITY_DAYS).for_each(|day| service_days.insert(day));
    let stop = |station, minute| TripStopInput {
        station,
        arrival: minute,
        departure: minute,
        boarding_allowed: true,
        alighting_allowed: true,
    };
    builder.add_trip(TripInput {
        stops: vec![stop(zurich, 540), stop(milan, 740)],
        service_days,
        train_label: TrainLabelInput {
            category: "EC".to_owned(),
            number: "1".to_owned(),
            agency: "SBB".to_owned(),
            offers_berths: false,
        },
    });
    let bundle = builder.build().expect("The train is valid.");
    LoadedTimetableBundle::write_bundle(&bundle, &TrackLengths::default(), &path)
        .expect("The path is writable.");
    let entry = ManifestEntry {
        version,
        format_version: BUNDLE_FORMAT_VERSION,
        valid_from: validity_start,
        valid_until: last_valid_day(validity_start, VALIDITY_DAYS),
        url: String::new(),
        size_bytes: 0,
        sha256: String::new(),
        minimum_app_version: MINIMUM_APP_VERSION.to_owned(),
    };
    let json = serde_json::to_string(&entry).expect("The entry is valid JSON.");
    std::fs::write(path.with_extension("json"), json).expect("The path is writable.");
}
