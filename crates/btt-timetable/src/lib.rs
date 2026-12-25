//! The compact timetable bundle: its format, a builder, the loader and a station index.
//!
//! A bundle holds a merged rail timetable in the layout the RAPTOR router needs. The builder
//! CLI writes it with `rkyv`, and the app maps the file into memory and reads it in place.
//!
//! `format` defines the layout of a bundle. `builder` assembles a bundle from stations, footpaths
//! and trips. `loaded` validates a bundle and reads it, and `station_index` finds the stations
//! near a place in it. `manifest` defines the list of the bundles that the app can download.

pub mod builder;
#[cfg(test)]
mod bundle_testing;
pub mod format;
pub mod loaded;
pub mod manifest;
pub mod station_index;

pub use builder::{
    BundleBuildError, BundleBuilder, FeedAttributionInput, StationInput, TrainLabelInput,
    TripInput, TripStopInput,
};
pub use format::{
    BUNDLE_FORMAT_VERSION, BundleLayoutPage, BundleStationIndex, BundleTripIndex, Footpath,
    LayoutPageIndex, LayoutPageKind, MinutesSinceServiceDateUtc, PackedPatternStop, PooledString,
    RaptorRoute, RaptorRouteIndex, RouteStopPosition, ServiceDayBitset, StopEventTimes,
    TimetableBundle,
};
pub use loaded::{BundleLoadError, LayoutPage, LoadedTimetableBundle};
pub use manifest::{MINIMUM_APP_VERSION, ManifestEntry, TimetableManifest, last_valid_day};
pub use station_index::{NearbyStation, StationIndex};
