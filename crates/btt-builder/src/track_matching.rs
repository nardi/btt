//! Measures the length of the track between stations that follow each other on a train.
//!
//! The timetable contains the position of a station but not the tracks of a train. The length is
//! therefore that of the shortest path over the tracks from `rail_network`, which can differ from
//! the route that a train takes. The fares need the length of the conventional line, so a path
//! contains a high-speed line only when no other path is short enough.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use btt_model::{GeoCoordinates, Latitude, Longitude};
use btt_timetable::{BundleStationIndex, TimetableBundle, TrackLengths};
use rstar::primitives::{GeomWithData, Line};
use rstar::{AABB, RTree};
use rustc_hash::{FxHashMap, FxHashSet};

use crate::rail_network::{RailNetwork, TrackUse};

/// Largest distance between a station and each track that trains can use there.
const STATION_RADIUS_METRES: f64 = 150.0;

/// Largest distance between a station and its nearest track, for a station with no track in
/// `STATION_RADIUS_METRES`.
const NEAREST_TRACK_METRES: f64 = 300.0;

/// Longest accepted path as a multiple of the straight distance. A longer path most likely
/// follows another line, because the extracts do not contain the real one.
const LONGEST_DETOUR: f64 = 1.5;

/// Length added to the longest accepted path, for stations that are close to each other.
const DETOUR_ALLOWANCE_METRES: f64 = 2_000.0;

/// Metres in one degree of latitude.
const METRES_PER_DEGREE: f64 = 111_195.0;

/// The track uses that a path can contain, in the order in which the search tries them.
const ALLOWED_TRACK_USES: [&[TrackUse]; 3] = [
    &[TrackUse::Conventional],
    &[TrackUse::Conventional, TrackUse::Freight],
    &[
        TrackUse::Conventional,
        TrackUse::Freight,
        TrackUse::HighSpeed,
    ],
];

/// How many pairs of stations got a track length.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TrackMatchingReport {
    /// Pairs with a track length.
    pub measured_pairs: usize,
    /// Pairs with a track near both stations but no path that is short enough.
    pub pairs_without_path: usize,
}

/// A straight piece of a track between two points.
#[derive(Debug, Clone, Copy)]
struct Segment {
    /// Index of the first point.
    from: u32,
    /// Index of the second point.
    to: u32,
    /// Which trains use the track.
    track_use: TrackUse,
    /// Length in metres.
    metres: f64,
}

/// The tracks as a graph, with an index to find the segments near a station.
pub struct TrackGraph {
    /// Where each point is.
    points: Vec<GeoCoordinates>,
    /// All segments.
    segments: Vec<Segment>,
    /// The segments at point `p` are `segments_by_point[row_offsets[p]..row_offsets[p + 1]]`.
    row_offsets: Vec<u32>,
    /// Indices of segments, point after point.
    segments_by_point: Vec<u32>,
    /// The segments by position, in degrees of longitude and latitude.
    segment_index: RTree<GeomWithData<Line<[f64; 2]>, u32>>,
}

/// The point of a segment that is nearest to a station.
#[derive(Debug, Clone, Copy)]
struct StationAccess {
    /// Index of the segment.
    segment: u32,
    /// Distance from the station to the point in metres.
    metres_to_track: f64,
    /// Distance along the segment from its first point in metres.
    metres_along: f64,
}

impl TrackGraph {
    /// Connects the tracks at the points that they share.
    pub fn new(network: &RailNetwork) -> Self {
        let mut points = Vec::new();
        let mut segments = Vec::new();
        let mut index_by_node: FxHashMap<i64, u32> = FxHashMap::default();
        for track in &network.tracks {
            let mut previous: Option<u32> = None;
            for point in &track.points {
                let index = *index_by_node.entry(point.node).or_insert_with(|| {
                    points.push(point.coordinates);
                    index_u32(points.len() - 1)
                });
                if let Some(from) = previous.replace(index) {
                    segments.push(Segment {
                        from,
                        to: index,
                        track_use: track.track_use,
                        metres: points[from as usize]
                            .haversine_distance_meters(points[index as usize]),
                    });
                }
            }
        }
        let mut row_offsets = vec![0_u32; points.len() + 1];
        for segment in &segments {
            row_offsets[segment.from as usize + 1] += 1;
            row_offsets[segment.to as usize + 1] += 1;
        }
        for point in 0..points.len() {
            row_offsets[point + 1] += row_offsets[point];
        }
        let mut next_position = row_offsets.clone();
        let mut segments_by_point = vec![0; segments.len() * 2];
        for (index, segment) in segments.iter().enumerate() {
            for point in [segment.from, segment.to] {
                let position = &mut next_position[point as usize];
                segments_by_point[*position as usize] = index_u32(index);
                *position += 1;
            }
        }
        let lines = segments
            .iter()
            .enumerate()
            .map(|(index, segment)| {
                let line = Line::new(
                    degrees(points[segment.from as usize]),
                    degrees(points[segment.to as usize]),
                );
                GeomWithData::new(line, index_u32(index))
            })
            .collect();
        Self {
            segment_index: RTree::bulk_load(lines),
            points,
            segments,
            row_offsets,
            segments_by_point,
        }
    }

    /// Returns the segments at which a train can stop at a station.
    fn station_accesses(&self, station: GeoCoordinates) -> Vec<StationAccess> {
        let [longitude, latitude] = degrees(station);
        let longitude_scale = METRES_PER_DEGREE * latitude.to_radians().cos();
        let reach = [
            NEAREST_TRACK_METRES / longitude_scale,
            NEAREST_TRACK_METRES / METRES_PER_DEGREE,
        ];
        let envelope = AABB::from_corners(
            [longitude - reach[0], latitude - reach[1]],
            [longitude + reach[0], latitude + reach[1]],
        );
        let mut accesses: Vec<StationAccess> = self
            .segment_index
            .locate_in_envelope_intersecting(envelope)
            .map(|line| {
                // Positions in metres from the station, on a plane.
                let segment = self.segments[line.data as usize];
                let [start, end] = [segment.from, segment.to].map(|point| {
                    let [x, y] = degrees(self.points[point as usize]);
                    [
                        (x - longitude) * longitude_scale,
                        (y - latitude) * METRES_PER_DEGREE,
                    ]
                });
                let direction = [end[0] - start[0], end[1] - start[1]];
                let squared_length = direction[0].powi(2) + direction[1].powi(2);
                let share = if squared_length > 0.0 {
                    (-(start[0] * direction[0] + start[1] * direction[1]) / squared_length)
                        .clamp(0.0, 1.0)
                } else {
                    0.0
                };
                StationAccess {
                    segment: line.data,
                    metres_to_track: (start[0] + share * direction[0])
                        .hypot(start[1] + share * direction[1]),
                    metres_along: share * segment.metres,
                }
            })
            .filter(|access| access.metres_to_track <= NEAREST_TRACK_METRES)
            .collect();
        accesses.sort_by(|one, other| one.metres_to_track.total_cmp(&other.metres_to_track));
        let near =
            accesses.partition_point(|access| access.metres_to_track <= STATION_RADIUS_METRES);
        accesses.truncate(near.max(1));
        accesses
    }

    /// Returns the length in metres of the shortest path between two stations, including the
    /// distance between each station and its track. Returns `None` when no path is short enough.
    fn track_metres(
        &self,
        stations: [GeoCoordinates; 2],
        accesses: [&[StationAccess]; 2],
    ) -> Option<f64> {
        let longest = stations[0].haversine_distance_meters(stations[1]) * LONGEST_DETOUR
            + DETOUR_ALLOWANCE_METRES;
        ALLOWED_TRACK_USES
            .iter()
            .find_map(|allowed| self.shortest_path(stations[1], accesses, allowed, longest))
    }

    /// Runs an A* search over the tracks with an allowed use. The estimate of the remaining
    /// length is the straight distance to the destination.
    fn shortest_path(
        &self,
        destination: GeoCoordinates,
        [starts, ends]: [&[StationAccess]; 2],
        allowed: &[TrackUse],
        longest: f64,
    ) -> Option<f64> {
        let is_allowed = |access: &&StationAccess| {
            allowed.contains(&self.segments[access.segment as usize].track_use)
        };
        let mut best = f64::INFINITY;
        // A path between two stations on one segment contains no point of the graph.
        for start in starts.iter().filter(is_allowed) {
            for end in ends.iter().filter(|end| end.segment == start.segment) {
                best = best.min(
                    start.metres_to_track
                        + (start.metres_along - end.metres_along).abs()
                        + end.metres_to_track,
                );
            }
        }
        let mut metres_from_point: FxHashMap<u32, f64> = FxHashMap::default();
        for end in ends.iter().filter(is_allowed) {
            for (point, metres) in self.metres_to_ends(end) {
                let known = metres_from_point.entry(point).or_insert(f64::INFINITY);
                *known = known.min(metres);
            }
        }
        let mut shortest: FxHashMap<u32, f64> = FxHashMap::default();
        let mut queue = BinaryHeap::new();
        let mut reach = |point: u32, metres: f64, queue: &mut BinaryHeap<_>| {
            let known = shortest.entry(point).or_insert(f64::INFINITY);
            if metres < *known {
                *known = metres;
                let remaining = self.points[point as usize].haversine_distance_meters(destination);
                let estimate = metres + remaining;
                // The destination is beside the track, so the estimate can be too high by the
                // distance that the last step to the station saves.
                if estimate <= longest {
                    queue.push(Reverse((Metres(estimate), Metres(metres), point)));
                }
            }
        };
        for start in starts.iter().filter(is_allowed) {
            for (point, metres) in self.metres_to_ends(start) {
                reach(point, metres, &mut queue);
            }
        }
        let mut settled: FxHashSet<u32> = FxHashSet::default();
        while let Some(Reverse((estimate, metres, point))) = queue.pop() {
            if estimate.0 >= best {
                break;
            }
            if !settled.insert(point) {
                continue;
            }
            if let Some(last) = metres_from_point.get(&point) {
                best = best.min(metres.0 + last);
            }
            let row = self.row_offsets[point as usize] as usize
                ..self.row_offsets[point as usize + 1] as usize;
            for &index in &self.segments_by_point[row] {
                let segment = &self.segments[index as usize];
                if allowed.contains(&segment.track_use) {
                    let other = if segment.from == point {
                        segment.to
                    } else {
                        segment.from
                    };
                    reach(other, metres.0 + segment.metres, &mut queue);
                }
            }
        }
        (best <= longest).then_some(best)
    }

    /// Returns both points of a station's segment with their distance to the station, by way of
    /// the track.
    fn metres_to_ends(&self, access: &StationAccess) -> [(u32, f64); 2] {
        let segment = &self.segments[access.segment as usize];
        [
            (segment.from, access.metres_to_track + access.metres_along),
            (
                segment.to,
                access.metres_to_track + segment.metres - access.metres_along,
            ),
        ]
    }
}

/// Measures the track between each pair of stations that follow each other on a train. A pair has
/// no length when a station has no track near it in the network, or when no path is short enough.
pub fn measure_track_lengths(
    bundle: &TimetableBundle,
    graph: &TrackGraph,
) -> (TrackLengths, TrackMatchingReport) {
    let places: Vec<GeoCoordinates> = bundle
        .stations
        .iter()
        .map(|station| GeoCoordinates {
            latitude: Latitude::from_microdegrees(station.latitude_microdegrees)
                .unwrap_or(Latitude::ZERO),
            longitude: Longitude::from_microdegrees(station.longitude_microdegrees)
                .unwrap_or(Longitude::ZERO),
        })
        .collect();
    let accesses: Vec<Vec<StationAccess>> = places
        .iter()
        .map(|&place| graph.station_accesses(place))
        .collect();
    let mut pairs: Vec<(BundleStationIndex, BundleStationIndex)> = consecutive_stops(bundle)
        .into_iter()
        .filter(|(one, other)| {
            !accesses[one.as_usize()].is_empty() && !accesses[other.as_usize()].is_empty()
        })
        .collect();
    pairs.sort_unstable();

    // The pairs are dealt out in turn, so each thread gets as many long searches as the others.
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
    let metres_by_pair: FxHashMap<_, _> = std::thread::scope(|scope| {
        let workers: Vec<_> = (0..threads)
            .map(|first| {
                let (pairs, places, accesses) = (&pairs, &places, &accesses);
                scope.spawn(move || {
                    pairs
                        .iter()
                        .skip(first)
                        .step_by(threads)
                        .filter_map(|&(one, other)| {
                            let [from, to] = [one.as_usize(), other.as_usize()];
                            let metres = graph.track_metres(
                                [places[from], places[to]],
                                [&accesses[from], &accesses[to]],
                            )?;
                            Some(((one, other), rounded_metres(metres)))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        workers
            .into_iter()
            .flat_map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    let report = TrackMatchingReport {
        measured_pairs: metres_by_pair.len(),
        pairs_without_path: pairs.len() - metres_by_pair.len(),
    };
    (TrackLengths::from_pairs(&metres_by_pair), report)
}

/// Returns the pairs of stations that follow each other on a route, with the lower index first.
fn consecutive_stops(
    bundle: &TimetableBundle,
) -> FxHashSet<(BundleStationIndex, BundleStationIndex)> {
    bundle
        .raptor_routes
        .iter()
        .flat_map(|route| {
            let first = route.first_pattern_stop_index as usize;
            bundle.pattern_stops[first..first + usize::from(route.stop_count)].windows(2)
        })
        .map(|stops| {
            let [one, other] = [stops[0].station(), stops[1].station()];
            (one.min(other), one.max(other))
        })
        .filter(|(one, other)| one != other)
        .collect()
}

/// A length in metres that can be ordered. The lengths are never NaN.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Metres(f64);

impl Eq for Metres {}

impl Ord for Metres {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl PartialOrd for Metres {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

/// Returns the longitude and latitude in degrees.
fn degrees(coordinates: GeoCoordinates) -> [f64; 2] {
    [
        coordinates.longitude.degrees(),
        coordinates.latitude.degrees(),
    ]
}

/// Returns an index as `u32`. The rail tracks of all of Europe have fewer points than that.
fn index_u32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(u32::MAX)
}

/// Rounds a length to whole metres.
#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
fn rounded_metres(metres: f64) -> u32 {
    metres.round() as u32
}

#[cfg(test)]
mod tests {
    use chrono::NaiveDate;

    use super::*;
    use crate::rail_network::{Track, TrackPoint};

    /// The nodes of the test network, as a number, a latitude and a longitude. Nodes 1 to 3 are
    /// on a straight line, and node 4 is north of the middle.
    const NODES: [(i64, f64, f64); 4] = [
        (1, 52.0, 5.0),
        (2, 52.0, 5.1),
        (3, 52.0, 5.2),
        (4, 52.03, 5.1),
    ];

    fn coordinates(latitude: f64, longitude: f64) -> GeoCoordinates {
        GeoCoordinates {
            latitude: Latitude::from_degrees(latitude).unwrap(),
            longitude: Longitude::from_degrees(longitude).unwrap(),
        }
    }

    /// Returns a graph of tracks, each with its use and the numbers of its nodes.
    fn graph(tracks: &[(TrackUse, &[i64])]) -> TrackGraph {
        let place = |node: i64| {
            let &(_, latitude, longitude) = NODES.iter().find(|entry| entry.0 == node).unwrap();
            coordinates(latitude, longitude)
        };
        TrackGraph::new(&RailNetwork::from_tracks(
            tracks
                .iter()
                .zip(1..)
                .map(|(&(track_use, nodes), way)| Track {
                    way,
                    track_use,
                    points: nodes
                        .iter()
                        .map(|&node| TrackPoint {
                            node,
                            coordinates: place(node),
                        })
                        .collect(),
                })
                .collect(),
            NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
        ))
    }

    /// Returns the length of the track between two places in whole kilometres and tenths.
    fn track_kilometres(graph: &TrackGraph, from: (f64, f64), to: (f64, f64)) -> Option<f64> {
        let places = [from, to].map(|(latitude, longitude)| coordinates(latitude, longitude));
        let accesses = places.map(|place| graph.station_accesses(place));
        if accesses.iter().any(Vec::is_empty) {
            return None;
        }
        let metres = graph.track_metres(places, [&accesses[0], &accesses[1]])?;
        Some((metres / 100.0).round() / 10.0)
    }

    const WEST: (f64, f64) = (52.0, 5.0);
    const EAST: (f64, f64) = (52.0, 5.2);

    #[test]
    fn the_shortest_path_sets_the_length() {
        let detour = graph(&[(TrackUse::Conventional, &[1, 4, 3])]);
        assert_eq!(track_kilometres(&detour, WEST, EAST), Some(15.2));
        let both = graph(&[
            (TrackUse::Conventional, &[1, 4, 3]),
            (TrackUse::Conventional, &[1, 2]),
            (TrackUse::Conventional, &[2, 3]),
        ]);
        assert_eq!(track_kilometres(&both, WEST, EAST), Some(13.7));
        assert_eq!(track_kilometres(&both, EAST, WEST), Some(13.7));
    }

    #[test]
    fn a_path_can_stay_on_one_segment() {
        let graph = graph(&[(TrackUse::Conventional, &[1, 3])]);
        assert_eq!(
            track_kilometres(&graph, (52.0, 5.05), (52.0, 5.1)),
            Some(3.4)
        );
    }

    #[test]
    fn a_high_speed_or_freight_track_needs_a_missing_conventional_one() {
        for track_use in [TrackUse::HighSpeed, TrackUse::Freight] {
            let direct = (track_use, &[1_i64, 2, 3][..]);
            let alone = graph(&[direct]);
            assert_eq!(track_kilometres(&alone, WEST, EAST), Some(13.7));
            let beside = graph(&[direct, (TrackUse::Conventional, &[1, 4, 3])]);
            assert_eq!(track_kilometres(&beside, WEST, EAST), Some(15.2));
        }
    }

    #[test]
    fn a_long_detour_gives_no_length() {
        // The path from node 1 to node 2 is 22.0 km, for a straight distance of 6.8 km.
        let graph = graph(&[(TrackUse::Conventional, &[1, 4, 3, 2])]);
        assert_eq!(track_kilometres(&graph, WEST, (52.0, 5.1)), None);
        assert_eq!(track_kilometres(&graph, WEST, EAST), Some(15.2));
    }

    #[test]
    fn a_station_without_a_track_nearby_has_no_length() {
        let graph = graph(&[(TrackUse::Conventional, &[1, 2, 3])]);
        // The first station is about 280 m from the track, and the second about 390 m.
        assert!(track_kilometres(&graph, (52.0025, 5.0), EAST).is_some());
        assert_eq!(track_kilometres(&graph, (52.0035, 5.0), EAST), None);
    }
}
