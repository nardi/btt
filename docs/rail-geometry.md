# Rail geometry plan

This document describes the track lengths in the timetable bundle and a plan for the track geometry. The lengths are in the bundle and the fares use them. The geometry is not. With it, the app can draw train lines along the real track instead of along the stored rail lines.

## Track lengths

The builder downloads the OpenStreetMap extracts in `rail_extract_urls` of `data/builder.toml`, which are the regions of the Netherlands and Poland. `rail_network.rs` reads the ways with a rail track from them and stores the tracks in a cache file. A build downloads the extracts again when the cache is more than 60 days old. The data is under the ODbL licence, and the bundle contains its attribution.

`track_matching.rs` measures the track between each pair of consecutive stops, with the first three steps of "Map matching". The path contains a freight line only when no path over conventional lines is short enough, and a high-speed line only when no path without one is short enough. A train that uses a high-speed line beside a conventional line therefore gets the length of the conventional line.

The section `BTTTRACK` of the bundle contains one length in metres per pair. An app that does not know the section ignores it, and the app accepts a bundle without it. `docs/price-model.md` describes how the fares use the lengths.

## Current state of the map

The app draws a train line with `snapRidePath` in `ui/shared/src/rail-snap.ts`. The function snaps each station to the rail lines of the offline base map and finds the shortest path in the graph of those lines. The stored lines are generalized to about 1.5 km, so a snapped line can differ from the real track by that distance. The function also fails for a station that is more than 3 km from a stored line. In that case the line is a straight piece or a curve from `curvedRidePath`.

On 1,920 routes sampled from a real bundle, 93% of the stations snapped, and 94% of the station pairs got a path. The other pairs get the straight piece or the curve. A line that is snapped to the stored lines does not show the real track at zoom levels above 10. At these levels the tiles of OpenFreeMap show the real track, and the two lines do not overlap.

## Goal

For each pair of consecutive stops on a route, the bundle stores a polyline of the real track. The polyline is accurate to about 100 m. The app draws it without any snapping at run time.

## Data sources

There are two possible sources. The builder can use both and prefer the first.

1. The `shapes.txt` file of a GTFS feed contains a polyline per trip. The builder does not read this file today. Not every feed has it, and some shapes are straight lines between the stops.
2. The OpenStreetMap extracts contain the tracks as ways with `railway=rail` and related values. The builder already reads the extracts of the Netherlands and Poland. The geometry of all of Europe needs the extracts of the other countries as well, which are tens of gigabytes in total.

## Map matching

The builder matches the stops of each route to the track graph of the filtered rail data. For each pair of consecutive stops, it takes these steps. The first three already exist for the track lengths.

1. It finds the tracks within 150 m of both stops, or the nearest track within 300 m when there are none.
2. It finds the shortest path between the two stops on the track graph.
3. It rejects the path when it is more than 1.5 times the straight distance plus 2 km. The pair then has no geometry.
4. It simplifies the path with the Douglas-Peucker algorithm and a tolerance of 50 m.

Many routes share a station pair, so the builder computes the polyline once per pair, keyed by the two station indices. The result for the direction A to B is the reverse of B to A. The bundle stores one direction only.

## Storage

The bundle stores the polylines in a new section. The section has an index from a station pair to an offset, and the points as deltas of 32-bit integers in units of 1e-6 degrees.

The size is not measured yet. An estimate is 5 to 10 MB compressed for all of Europe. The first step of the work is a measurement on one country, for example Austria. If the size is too large, the builder can raise the tolerance or store only the pairs of long-distance routes.

## Bundle format

The new section needs no new bundle format version, because an app that does not know a section ignores it. A bundle without the section stays valid, and the app falls back to the current behavior. The functions `LoadedTimetableBundle::open` and `route` in `btt-timetable` have to read the section when it is there. The Rust side returns the polyline of a station pair, and the bindings expose it in `TrainRide`.

## Fallback order

The app draws a train line with the first source that has a result:

1. The polyline from the bundle, when each pair of the ride has one.
2. `snapRidePath` on the stored rail lines.
3. `curvedRidePath` through the stations.

A ride can mix sources 1 and 2 when only some pairs have a polyline. The line has to start and end at the station coordinates in every case.

## Risks

- Matching can choose a wrong track at a junction where two tracks run in parallel. Mitigation: use the length limit and compare the result with the shape of the feed when it exists.
- High-speed lines and the classic lines can run side by side. A route that uses the other one gets a line that is a few kilometers off. A check against the travel time of the trip can reject the worst cases.
- Ferries and car trains have no track. The matching has to skip a pair when the route type is not rail.
- A builder run takes longer. The measurement on one country gives the cost, and the result can be cached per feed version.

## Test plan

1. A unit test of the matching with a synthetic track graph that has a junction and a parallel track.
2. A test that reads a section of the bundle and checks that the first and last point of each polyline are within 300 m of the stations.
3. A test of the fallback order in `rideLines`, with and without the section.
4. A sample of 1,000 pairs from a real bundle. The test reports the share of pairs that have a polyline, and the share that are longer than 1.3 times the straight distance.
5. A visual check at zoom levels 6, 10 and 14, with both themes, that the line overlaps the rail lines of the tiles.
