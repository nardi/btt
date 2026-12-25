//! The layout of a timetable bundle, as flat arrays that refer to each other by index.
//!
//! `rkyv` archives these types so the app can map a bundle file into memory and read it without
//! parsing. The archived forms keep the same field names, with integers in little-endian order.
//! The module is separate from [`builder`](crate::builder) and [`loaded`](crate::loaded), so the
//! writer and the reader of a bundle share one definition of the layout.

use std::num::NonZeroU32;

use rkyv::{Archive, Deserialize, Serialize};

/// A merged, deduplicated timetable in the layout RAPTOR needs.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct TimetableBundle {
    /// Facts about the bundle as a whole.
    pub header: BundleHeader,
    /// Every station with at least one trip.
    pub stations: Vec<BundleStation>,
    /// IANA names of the time zones `BundleStation::time_zone` refers to.
    pub time_zone_names: Vec<PooledString>,
    /// Per station, the routes that stop there.
    pub route_stops_by_station: CompressedSparseRows<RouteStopPosition>,
    /// Per station, the footpaths that start there.
    pub footpaths_by_station: CompressedSparseRows<Footpath>,
    /// Union of the service days of all trips that stop at each station.
    pub service_days_by_station: Vec<ServiceDayBitset>,
    /// Routes as RAPTOR scans them.
    pub raptor_routes: Vec<RaptorRoute>,
    /// Stop sequences of all routes, route after route.
    pub pattern_stops: Vec<PackedPatternStop>,
    /// All trips, route after route.
    pub trips: Vec<BundleTrip>,
    /// Trip-major. See `RaptorRoute::first_stop_event_index`.
    pub stop_events: Vec<StopEventTimes>,
    /// Each distinct service day bitset once.
    pub distinct_service_days: Vec<ServiceDayBitset>,
    /// Each distinct train label once.
    pub train_labels: Vec<BundleTrainLabel>,
    /// Each page that shows the layout of trains once, for the labels that refer to one.
    pub layout_pages: Vec<BundleLayoutPage>,
    /// Text of every `PooledString`.
    pub string_pool: String,
    /// Feeds that went into the bundle.
    pub feed_attributions: Vec<FeedAttribution>,
}

/// Facts about the bundle as a whole.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct BundleHeader {
    /// Always `BUNDLE_MAGIC`.
    pub magic: [u8; 8],
    /// Layout version, `BUNDLE_FORMAT_VERSION` when written.
    pub format_version: u32,
    /// Version of the data as `yyyymmddNN`.
    pub bundle_version: u32,
    /// First day of the validity window, in days since 1970-01-01.
    pub validity_start_days_since_epoch: i32,
    /// Number of days in the validity window.
    pub validity_days: u16,
}

/// Changes whenever the layout of `TimetableBundle` changes, so an app never reads a bundle it
/// does not understand.
pub const BUNDLE_FORMAT_VERSION: u32 = 3;

/// Marks the start of every bundle file.
pub(crate) const BUNDLE_MAGIC: [u8; 8] = *b"BTTBUNDL";

/// Longest validity window a bundle can cover, limited by the width of `ServiceDayBitset`.
pub(crate) const MAXIMUM_VALIDITY_DAYS: u16 = 128;

/// A station that trips stop at.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub struct BundleStation {
    /// Name shown to the traveller.
    pub name: PooledString,
    /// Latitude in millionths of a degree.
    pub latitude_microdegrees: i32,
    /// Longitude in millionths of a degree.
    pub longitude_microdegrees: i32,
    /// IANA time zone of the station.
    pub time_zone: TimeZoneIndex,
    /// Station ID in the Trainline stations dataset, when the builder matched one.
    pub trainline_station_id: Option<NonZeroU32>,
}

/// A walking or local transit connection between two stations.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct Footpath {
    /// Station the footpath leads to.
    pub to_station: BundleStationIndex,
    /// Time to get there.
    pub duration_minutes: u16,
}

/// Variable-length lists per item, stored as one array of values and one of row offsets.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, PartialEq, Eq, Default)]
pub struct CompressedSparseRows<T> {
    /// Values of row `i` are `values[row_offsets[i]..row_offsets[i + 1]]`.
    pub row_offsets: Vec<u32>,
    /// All values, row after row.
    pub values: Vec<T>,
}

/// Trips with the same stop pattern where no trip overtakes another. RAPTOR scans these.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct RaptorRoute {
    /// Index of the route's first stop in `TimetableBundle::pattern_stops`.
    pub first_pattern_stop_index: u32,
    /// Number of stops of every trip on the route.
    pub stop_count: u16,
    /// Index of the route's first trip in `TimetableBundle::trips`. Trips are sorted by
    /// departure from the first stop.
    pub first_trip_index: u32,
    /// Number of trips on the route.
    pub trip_count: u32,
    /// Times of trip `t` on this route start at `first_stop_event_index + t * stop_count`.
    pub first_stop_event_index: u32,
    /// Longest trip on this route in whole days, rounded up. A trip can reach a stop this many
    /// days after its service date.
    pub longest_trip_days: u8,
}

/// A place where a RAPTOR route stops at a station, as its position in the route's stop
/// sequence.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct RouteStopPosition {
    /// The route.
    pub raptor_route: RaptorRouteIndex,
    /// Position of the station in the route's stop sequence.
    pub stop_position: u16,
}

/// A stop of a stop pattern, packed into 32 bits.
///
/// The low 30 bits hold the bundle station index, bit 30 means passengers may not board and
/// bit 31 means passengers may not alight.
#[derive(
    Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct PackedPatternStop(pub u32);

impl PackedPatternStop {
    /// Largest station index that fits in the packed form.
    pub const MAXIMUM_STATION_INDEX: u32 = (1 << 30) - 1;
    const NO_BOARDING_BIT: u32 = 1 << 30;
    const NO_ALIGHTING_BIT: u32 = 1 << 31;

    /// Packs a station and its boarding rules. Returns `None` for a station index that does
    /// not fit.
    pub const fn new(
        station: BundleStationIndex,
        boarding_allowed: bool,
        alighting_allowed: bool,
    ) -> Option<Self> {
        if station.0 > Self::MAXIMUM_STATION_INDEX {
            return None;
        }
        let mut packed = station.0;
        if !boarding_allowed {
            packed |= Self::NO_BOARDING_BIT;
        }
        if !alighting_allowed {
            packed |= Self::NO_ALIGHTING_BIT;
        }
        Some(Self(packed))
    }

    /// Returns the station.
    pub const fn station(self) -> BundleStationIndex {
        BundleStationIndex(self.0 & Self::MAXIMUM_STATION_INDEX)
    }

    /// Returns whether passengers may board here.
    pub const fn boarding_allowed(self) -> bool {
        self.0 & Self::NO_BOARDING_BIT == 0
    }

    /// Returns whether passengers may alight here.
    pub const fn alighting_allowed(self) -> bool {
        self.0 & Self::NO_ALIGHTING_BIT == 0
    }
}

/// One trip, which runs on the days of its service day bitset.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct BundleTrip {
    /// Days on which the trip runs.
    pub service_days: ServiceDayBitsetIndex,
    /// How the train is shown to the traveller.
    pub train_label: TrainLabelIndex,
}

/// Arrival and departure of one trip at one stop.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct StopEventTimes {
    /// When the trip arrives.
    pub arrival: MinutesSinceServiceDateUtc,
    /// When the trip departs, never before the arrival.
    pub departure: MinutesSinceServiceDateUtc,
}

/// Minutes since 00:00 UTC on the UTC service date of a trip. Can pass 1,440 for trips that run
/// past midnight.
#[derive(
    Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord,
)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct MinutesSinceServiceDateUtc(pub u16);

/// Days on which a trip runs, as bits over the bundle's validity window.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct ServiceDayBitset(pub [u64; 2]);

impl ServiceDayBitset {
    /// Returns whether bit `day` is set. Days outside the window are never set.
    pub const fn runs_on(self, day: u16) -> bool {
        if day >= MAXIMUM_VALIDITY_DAYS {
            return false;
        }
        self.0[(day / 64) as usize] & (1 << (day % 64)) != 0
    }

    /// Sets bit `day`. Days outside the window are ignored.
    pub fn insert(&mut self, day: u16) {
        if day < MAXIMUM_VALIDITY_DAYS {
            self.0[usize::from(day / 64)] |= 1 << (day % 64);
        }
    }

    /// Returns the days set in either bitset.
    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self([self.0[0] | other.0[0], self.0[1] | other.0[1]])
    }

    /// Returns whether no day is set.
    pub const fn is_empty(self) -> bool {
        self.0[0] == 0 && self.0[1] == 0
    }

    /// Returns the highest day that is set, or `None` when no day is set.
    pub fn last_day(self) -> Option<u16> {
        let (word, first_day_of_word) = if self.0[1] == 0 {
            (self.0[0], 0)
        } else {
            (self.0[1], 64)
        };
        // The highest set bit of the word is the base 2 logarithm rounded down.
        let day = first_day_of_word + word.checked_ilog2()?;
        u16::try_from(day).ok()
    }
}

impl ArchivedServiceDayBitset {
    /// Returns the native bitset.
    pub fn to_native(&self) -> ServiceDayBitset {
        ServiceDayBitset([self.0[0].to_native(), self.0[1].to_native()])
    }
}

/// How a train is shown to the traveller, shared by all trips of the same train.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct BundleTrainLabel {
    /// Product or category, such as "ICE".
    pub category: PooledString,
    /// Train number within the category.
    pub number: PooledString,
    /// Name of the operating agency.
    pub agency: PooledString,
    /// Whether the train has couchettes or sleepers.
    pub offers_berths: bool,
    /// The page that shows the layout of the train, if the builder found one.
    pub layout_page: Option<LayoutPageIndex>,
}

/// A page of a site that shows the layout of trains, as the site names its parts. The planner
/// builds the address of the page from it.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct BundleLayoutPage {
    /// What the page is about.
    pub kind: LayoutPageKind,
    /// Code of the operator or country on the site, such as "DB".
    pub operator: PooledString,
    /// Category on the site, such as "ICE". Empty for the list of an operator.
    pub category: PooledString,
    /// Train number on the site. Empty for lists.
    pub number: PooledString,
    /// Timetable year of the page, such as 2026.
    pub year: u16,
}

/// What a page that shows the layout of a train is about.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[rkyv(derive(Debug, Clone, Copy, PartialEq, Eq))]
pub enum LayoutPageKind {
    /// The page of the train itself.
    Train,
    /// The page of a train with the same category and number but another operator.
    ApproximateTrain,
    /// The list of the trains of one category and operator.
    CategoryList,
    /// The list of the trains of one operator.
    OperatorList,
}

/// Source and license of a feed that went into the bundle.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct FeedAttribution {
    /// Name of the feed, such as "DELFI".
    pub feed_name: PooledString,
    /// License of the feed, such as "CC-BY-4.0".
    pub license: PooledString,
    /// Where the feed or its license is published.
    pub url: PooledString,
}

/// A string stored in `TimetableBundle::string_pool`.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[rkyv(derive(Debug, Clone, Copy))]
pub struct PooledString {
    /// Byte offset of the string in the pool.
    pub byte_offset: u32,
    /// Length of the string in bytes.
    pub byte_length: u16,
}

/// Defines a `u32` index into one array of the bundle, so an index into one array cannot be used
/// on another.
macro_rules! bundle_index {
    ($(#[$type_meta:meta])* $type_name:ident) => {
        $(#[$type_meta])*
        #[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[rkyv(derive(Debug, Clone, Copy, PartialEq, Eq, Hash))]
        pub struct $type_name(pub u32);

        impl $type_name {
            /// Returns the index as a `usize` for slice access.
            pub const fn as_usize(self) -> usize {
                self.0 as usize
            }
        }

        impl $crate::format::ArchivedIndex for <$type_name as Archive>::Archived {
            type Native = $type_name;

            fn to_native(&self) -> $type_name {
                $type_name(self.0.to_native())
            }
        }
    };
}

bundle_index! {
    /// Points into `TimetableBundle::stations`.
    BundleStationIndex
}

bundle_index! {
    /// Points into `TimetableBundle::raptor_routes`.
    RaptorRouteIndex
}

bundle_index! {
    /// Points into `TimetableBundle::trips`.
    BundleTripIndex
}

bundle_index! {
    /// Points into `TimetableBundle::distinct_service_days`.
    ServiceDayBitsetIndex
}

bundle_index! {
    /// Points into `TimetableBundle::train_labels`.
    TrainLabelIndex
}

bundle_index! {
    /// Points into `TimetableBundle::layout_pages`.
    LayoutPageIndex
}

/// Points into `TimetableBundle::time_zone_names`.
#[derive(Archive, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[rkyv(derive(Debug, Clone, Copy, PartialEq, Eq))]
pub struct TimeZoneIndex(pub u16);

/// Converts an archived index back to its native type.
pub(crate) trait ArchivedIndex {
    /// The native index type.
    type Native;

    /// Returns the native index.
    fn to_native(&self) -> Self::Native;
}

#[cfg(test)]
mod tests {
    //! The tests write the tables of a bundle with one trip by hand, to show how they refer to
    //! each other.

    use rkyv::rancor;

    use crate::format::{
        ArchivedIndex, ArchivedTimetableBundle, BUNDLE_FORMAT_VERSION, BUNDLE_MAGIC, BundleHeader,
        BundleLayoutPage, BundleStation, BundleStationIndex, BundleTrainLabel, BundleTrip,
        BundleTripIndex, CompressedSparseRows, FeedAttribution, Footpath, LayoutPageIndex,
        LayoutPageKind, MinutesSinceServiceDateUtc, PackedPatternStop, PooledString, RaptorRoute,
        RaptorRouteIndex, RouteStopPosition, ServiceDayBitset, ServiceDayBitsetIndex,
        StopEventTimes, TimeZoneIndex, TimetableBundle, TrainLabelIndex,
    };

    /// The text that every pooled string of the bundle points into.
    const STRINGS: &str = "KölnAachenEurope/BerlinRE9NRWCC0";

    /// Returns the position of a part of `STRINGS`.
    fn pooled(part: &str) -> PooledString {
        PooledString {
            byte_offset: u32::try_from(STRINGS.find(part).unwrap()).unwrap(),
            byte_length: u16::try_from(part.len()).unwrap(),
        }
    }

    /// Returns the text of a pooled string.
    fn text(string: PooledString) -> &'static str {
        let start = string.byte_offset as usize;
        &STRINGS[start..start + usize::from(string.byte_length)]
    }

    /// Returns a bundle with a train from Köln to Aachen that runs on the first day.
    fn one_trip_bundle() -> TimetableBundle {
        let cologne = BundleStationIndex(0);
        let aachen = BundleStationIndex(1);
        let mut first_day = ServiceDayBitset::default();
        first_day.insert(0);
        let station = |name, latitude_microdegrees, longitude_microdegrees| BundleStation {
            name: pooled(name),
            latitude_microdegrees,
            longitude_microdegrees,
            time_zone: TimeZoneIndex(0),
            trainline_station_id: None,
        };
        let times = |minutes| StopEventTimes {
            arrival: MinutesSinceServiceDateUtc(minutes),
            departure: MinutesSinceServiceDateUtc(minutes),
        };
        let route_stop = |stop_position| RouteStopPosition {
            raptor_route: RaptorRouteIndex(0),
            stop_position,
        };
        TimetableBundle {
            header: BundleHeader {
                magic: BUNDLE_MAGIC,
                format_version: BUNDLE_FORMAT_VERSION,
                bundle_version: 2_026_100_100,
                validity_start_days_since_epoch: 20_727,
                validity_days: 1,
            },
            stations: vec![
                station("Köln", 50_943_000, 6_958_900),
                station("Aachen", 50_767_800, 6_091_500),
            ],
            time_zone_names: vec![pooled("Europe/Berlin")],
            route_stops_by_station: CompressedSparseRows {
                row_offsets: vec![0, 1, 2],
                values: vec![route_stop(0), route_stop(1)],
            },
            footpaths_by_station: CompressedSparseRows {
                row_offsets: vec![0, 1, 1],
                values: vec![Footpath {
                    to_station: aachen,
                    duration_minutes: 45,
                }],
            },
            service_days_by_station: vec![first_day; 2],
            raptor_routes: vec![RaptorRoute {
                first_pattern_stop_index: 0,
                stop_count: 2,
                first_trip_index: 0,
                trip_count: 1,
                first_stop_event_index: 0,
                longest_trip_days: 1,
            }],
            pattern_stops: vec![
                PackedPatternStop::new(cologne, true, false).unwrap(),
                PackedPatternStop::new(aachen, false, true).unwrap(),
            ],
            trips: vec![BundleTrip {
                service_days: ServiceDayBitsetIndex(0),
                train_label: TrainLabelIndex(0),
            }],
            stop_events: vec![times(600), times(650)],
            distinct_service_days: vec![first_day],
            train_labels: vec![BundleTrainLabel {
                category: pooled("RE"),
                number: pooled("9"),
                agency: pooled("NRW"),
                offers_berths: false,
                layout_page: Some(LayoutPageIndex(0)),
            }],
            layout_pages: vec![BundleLayoutPage {
                kind: LayoutPageKind::OperatorList,
                operator: pooled("NRW"),
                category: pooled(""),
                number: pooled(""),
                year: 2026,
            }],
            string_pool: STRINGS.to_owned(),
            feed_attributions: vec![FeedAttribution {
                feed_name: pooled("NRW"),
                license: pooled("CC0"),
                url: pooled(""),
            }],
        }
    }

    /// A trip leads through the indices to its route, stops, times and train.
    #[test]
    fn the_tables_refer_to_each_other_by_index() {
        let bundle = one_trip_bundle();
        let trip = BundleTripIndex(0);
        let route = bundle.raptor_routes[0];
        let names: Vec<_> = (0..route.stop_count)
            .map(|position| {
                let index = route.first_pattern_stop_index as usize + usize::from(position);
                let station = bundle.pattern_stops[index].station();
                text(bundle.stations[station.as_usize()].name)
            })
            .collect();
        assert_eq!(names, ["Köln", "Aachen"]);
        let label = bundle.trips[trip.as_usize()].train_label;
        let label = bundle.train_labels[label.as_usize()];
        assert_eq!((text(label.category), text(label.number)), ("RE", "9"));
        let page = bundle.layout_pages[label.layout_page.unwrap().as_usize()];
        assert_eq!(page.kind, LayoutPageKind::OperatorList);
        assert_eq!(text(bundle.feed_attributions[0].license), "CC0");
    }

    /// The values of row `i` lie between the offsets `i` and `i + 1`.
    #[test]
    fn row_offsets_split_the_values_into_rows() {
        let footpaths = one_trip_bundle().footpaths_by_station;
        let row = |station: usize| {
            let start = footpaths.row_offsets[station] as usize;
            &footpaths.values[start..footpaths.row_offsets[station + 1] as usize]
        };
        assert_eq!(row(0).len(), 1);
        assert!(row(1).is_empty());
    }

    /// The archived form has the same fields, and its indices convert back to native ones.
    #[test]
    fn an_archived_bundle_is_read_in_place() {
        let bytes = rkyv::to_bytes::<rancor::Error>(&one_trip_bundle()).unwrap();
        let archived = rkyv::access::<ArchivedTimetableBundle, rancor::Error>(&bytes).unwrap();
        assert_eq!(archived.header.magic, BUNDLE_MAGIC);
        let label = ArchivedIndex::to_native(&archived.trips[0].train_label);
        assert_eq!(label, TrainLabelIndex(0));
        assert_eq!(
            archived.service_days_by_station[0].to_native(),
            one_trip_bundle().service_days_by_station[0]
        );
    }

    mod service_days {
        //! `ServiceDayBitset` has one bit for each day of the validity window.

        use crate::format::{MAXIMUM_VALIDITY_DAYS, ServiceDayBitset};

        /// Days in both words of the bitset can be set, and days past the window are ignored.
        #[test]
        fn service_day_bitset_covers_both_words() {
            let mut days = ServiceDayBitset::default();
            days.insert(3);
            days.insert(100);
            days.insert(MAXIMUM_VALIDITY_DAYS + 72);
            assert!(days.runs_on(3) && days.runs_on(100));
            assert!(!days.runs_on(4) && !days.runs_on(MAXIMUM_VALIDITY_DAYS + 72));
        }

        /// The union of two bitsets has the days of both.
        #[test]
        fn a_union_has_the_days_of_both() {
            let mut first = ServiceDayBitset::default();
            first.insert(1);
            let mut second = ServiceDayBitset::default();
            assert!(second.is_empty());
            second.insert(70);
            let both = first.union(second);
            assert!(both.runs_on(1) && both.runs_on(70));
        }

        /// The last day is the highest set bit of either word.
        #[test]
        fn last_day_is_the_highest_set_bit_of_either_word() {
            let mut days = ServiceDayBitset::default();
            assert_eq!(days.last_day(), None);
            for day in [0, 63, 64, 127] {
                days.insert(day);
                assert_eq!(days.last_day(), Some(day));
            }
        }
    }

    /// A pattern stop keeps the station and both boarding rules in 32 bits.
    #[test]
    fn packed_pattern_stop_keeps_station_and_flags() {
        let packed = PackedPatternStop::new(BundleStationIndex(12_345), false, true).unwrap();
        assert_eq!(packed.station(), BundleStationIndex(12_345));
        assert!(!packed.boarding_allowed());
        assert!(packed.alighting_allowed());
    }

    /// A station index of 2 to the power 30 or more does not fit in a pattern stop.
    #[test]
    fn a_large_station_index_cannot_be_packed() {
        assert!(PackedPatternStop::new(BundleStationIndex(1 << 30), true, true).is_none());
    }
}
