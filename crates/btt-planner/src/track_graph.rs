//! Finds the shortest route over the tracks between two stations. Some operators set the price of
//! a ticket by that route, even when the train makes a detour.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use btt_model::RideTrackLength;
use btt_timetable::{BundleStationIndex, LoadedTimetableBundle};
use rustc_hash::FxHashMap;

/// An undirected graph with an edge between every two stations that have a track length in the
/// bundle. These are stations that follow each other on some train.
#[derive(Debug, Default)]
pub(crate) struct TrackGraph {
    /// Neighbours of each station that has any, with the length of the track to them in metres.
    neighbours: FxHashMap<u32, Vec<(u32, u32)>>,
}

impl TrackGraph {
    /// Builds the graph from the track lengths of a bundle.
    pub(crate) fn new(bundle: &LoadedTimetableBundle) -> Self {
        Self::from_edges(bundle.track_lengths())
    }

    /// Builds the graph from pairs of stations with the length of the track between them.
    fn from_edges(
        edges: impl IntoIterator<Item = (BundleStationIndex, BundleStationIndex, u32)>,
    ) -> Self {
        let mut neighbours: FxHashMap<u32, Vec<(u32, u32)>> = FxHashMap::default();
        for (one, other, metres) in edges {
            neighbours.entry(one.0).or_default().push((other.0, metres));
            neighbours.entry(other.0).or_default().push((one.0, metres));
        }
        Self { neighbours }
    }

    /// Returns the track lengths of a ride with the given stops, or `None` when some part of the
    /// ride has no track length.
    pub(crate) fn ride_track_length(
        &self,
        stops: &[BundleStationIndex],
    ) -> Option<RideTrackLength> {
        let along_stops_metres = stops
            .windows(2)
            .map(|hop| self.edge_metres(hop[0], hop[1]))
            .sum::<Option<u32>>()?;
        let (first, last) = (stops.first()?, stops.last()?);
        Some(RideTrackLength {
            along_stops_metres,
            shortest_metres: self.shortest_metres(*first, *last, along_stops_metres),
        })
    }

    /// Returns the length of the track between two stations that follow each other on a train.
    pub(crate) fn edge_metres(
        &self,
        one: BundleStationIndex,
        other: BundleStationIndex,
    ) -> Option<u32> {
        if one == other {
            return Some(0);
        }
        self.neighbours
            .get(&one.0)?
            .iter()
            .find(|&&(neighbour, _)| neighbour == other.0)
            .map(|&(_, metres)| metres)
    }

    /// Returns the length of the shortest route between two stations with Dijkstra's algorithm.
    /// `known_metres` is the length of a known route, and the search ignores longer routes.
    fn shortest_metres(
        &self,
        from: BundleStationIndex,
        to: BundleStationIndex,
        known_metres: u32,
    ) -> u32 {
        let mut reached: FxHashMap<u32, u32> = FxHashMap::default();
        reached.insert(from.0, 0);
        let mut queue = BinaryHeap::from([Reverse((0u32, from.0))]);
        while let Some(Reverse((length, station))) = queue.pop() {
            if station == to.0 {
                return length;
            }
            if reached.get(&station).is_some_and(|&best| best < length) {
                continue;
            }
            for &(neighbour, metres) in self.neighbours.get(&station).into_iter().flatten() {
                let neighbour_length = length + metres;
                if neighbour_length < known_metres
                    && reached
                        .get(&neighbour)
                        .is_none_or(|&best| neighbour_length < best)
                {
                    reached.insert(neighbour, neighbour_length);
                    queue.push(Reverse((neighbour_length, neighbour)));
                }
            }
        }
        known_metres
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Returns the graph of a train that makes a detour from 0 over 1 and 2 to 3, and of a line
    /// from 0 over 4 to 3.
    fn detour_graph() -> TrackGraph {
        let edges = [
            (0, 1, 5_000),
            (1, 2, 6_000),
            (2, 3, 7_000),
            (0, 4, 4_000),
            (3, 4, 8_000),
        ];
        TrackGraph::from_edges(edges.map(|(one, other, metres)| {
            (BundleStationIndex(one), BundleStationIndex(other), metres)
        }))
    }

    /// Returns both track lengths of a ride over the stations with these indexes.
    fn metres(stops: &[u32]) -> Option<(u32, u32)> {
        let stops: Vec<_> = stops.iter().copied().map(BundleStationIndex).collect();
        detour_graph()
            .ride_track_length(&stops)
            .map(|length| (length.along_stops_metres, length.shortest_metres))
    }

    #[test]
    fn a_ride_with_a_detour_has_a_shorter_route() {
        assert_eq!(metres(&[0, 1, 2, 3]), Some((18_000, 12_000)));
        assert_eq!(metres(&[3, 2, 1, 0]), Some((18_000, 12_000)));
    }

    #[test]
    fn a_ride_on_the_shortest_route_has_two_equal_lengths() {
        assert_eq!(metres(&[0, 4, 3]), Some((12_000, 12_000)));
        assert_eq!(metres(&[1, 2]), Some((6_000, 6_000)));
    }

    #[test]
    fn a_ride_with_an_unknown_part_has_no_length() {
        assert_eq!(metres(&[0, 1, 3]), None);
        assert_eq!(metres(&[7, 8]), None);
        assert_eq!(metres(&[]), None);
    }
}
