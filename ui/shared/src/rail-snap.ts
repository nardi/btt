// Snaps train lines to the stored rail network of the offline base map.
//
// The network is a graph of the vertices of the stored rail lines, which are the lines that the
// map draws below zoom level 8 and when it is offline. Two vertices that have the same coordinates
// are one node, which is how the lines join at a junction. A stored line is accurate to about
// 1.5 kilometres, so a snapped line follows the stored line and can differ from the real track by
// that distance. A pair of stations is snapped only when a path exists that is not much longer
// than the straight distance. Otherwise `snapRidePath` draws a straight piece for the pair.

import type { GeoCoordinates } from "./bindings";
import { basemapAddress } from "./offline-basemap";

/** A point as `[longitude, latitude]` in degrees, as in GeoJSON. */
export type LongitudeLatitude = [number, number];

/** How far from a rail line a station can be and still snap to it, in meters. */
const snapRadiusMeters = 3000;

/**
 * The longest path that a pair of stations can have, as a multiple of the straight distance plus
 * a fixed distance. A longer path is a detour over lines that do not join, so it is not used.
 */
const detourFactor = 2;
const detourExtraMeters = 5000;

/** The size of a cell of the search grid, in degrees. */
const cellDegrees = 0.1;

/** Meters per degree of latitude, and of longitude at the equator. */
const metersPerDegreeLatitude = 110_574;
const metersPerDegreeLongitude = 111_320;

/** The rail network as a graph. Build it with `buildRailNetwork`. */
export interface RailNetwork {
  /** The longitude and the latitude of each node, as pairs in one array. */
  nodeCoordinates: Float64Array;
  /** The nodes that each node has an edge to. */
  neighbours: number[][];
  /** The length in meters of the edge to the neighbour at the same position. */
  neighbourLengths: number[][];
  /** The edges that touch each cell of the search grid, as pairs of nodes. */
  grid: Map<number, [number, number][]>;
}

/** A point on an edge of the network. */
interface SnappedPoint {
  /** The nodes at the two ends of the edge. */
  edge: [number, number];
  /** The position on the edge, from 0 at the first node to 1 at the second. */
  fraction: number;
  /** The length of the edge in meters. */
  edgeLength: number;
  /** The coordinates of the point. */
  point: LongitudeLatitude;
}

/** Returns the distance in meters between two points, on a flat map around their latitude. */
function distanceMeters(first: LongitudeLatitude, second: LongitudeLatitude): number {
  const meanLatitude = ((first[1] + second[1]) / 2) * (Math.PI / 180);
  const east = (second[0] - first[0]) * metersPerDegreeLongitude * Math.cos(meanLatitude);
  const north = (second[1] - first[1]) * metersPerDegreeLatitude;
  return Math.hypot(east, north);
}

/** Returns the key of the grid cell that holds a point. */
function cellKey(longitude: number, latitude: number): number {
  const column = Math.floor(longitude / cellDegrees);
  const row = Math.floor(latitude / cellDegrees);
  return column * 100_000 + row;
}

/** Returns the network of the given lines. */
export function buildRailNetwork(lines: LongitudeLatitude[][]): RailNetwork {
  const nodeByCoordinates = new Map<string, number>();
  const coordinates: number[] = [];
  const neighbours: number[][] = [];
  const neighbourLengths: number[][] = [];
  const grid = new Map<number, [number, number][]>();

  function nodeAt(point: LongitudeLatitude): number {
    const key = `${point[0]},${point[1]}`;
    let node = nodeByCoordinates.get(key);
    if (node === undefined) {
      node = neighbours.length;
      nodeByCoordinates.set(key, node);
      coordinates.push(point[0], point[1]);
      neighbours.push([]);
      neighbourLengths.push([]);
    }
    return node;
  }

  function addEdge(first: number, second: number, firstPoint: LongitudeLatitude, secondPoint: LongitudeLatitude) {
    if (first === second || neighbours[first]?.includes(second)) {
      return;
    }
    const length = distanceMeters(firstPoint, secondPoint);
    neighbours[first]?.push(second);
    neighbourLengths[first]?.push(length);
    neighbours[second]?.push(first);
    neighbourLengths[second]?.push(length);
    // The edge goes into every cell that its bounding box touches.
    const [westColumn, eastColumn] = [firstPoint[0], secondPoint[0]]
      .map((value) => Math.floor(value / cellDegrees))
      .sort((a, b) => a - b) as [number, number];
    const [southRow, northRow] = [firstPoint[1], secondPoint[1]]
      .map((value) => Math.floor(value / cellDegrees))
      .sort((a, b) => a - b) as [number, number];
    for (let column = westColumn; column <= eastColumn; column += 1) {
      for (let row = southRow; row <= northRow; row += 1) {
        const key = column * 100_000 + row;
        const cell = grid.get(key);
        if (cell === undefined) {
          grid.set(key, [[first, second]]);
        } else {
          cell.push([first, second]);
        }
      }
    }
  }

  for (const line of lines) {
    for (let index = 1; index < line.length; index += 1) {
      const previous = line[index - 1];
      const current = line[index];
      if (previous !== undefined && current !== undefined) {
        addEdge(nodeAt(previous), nodeAt(current), previous, current);
      }
    }
  }
  return { nodeCoordinates: Float64Array.from(coordinates), neighbours, neighbourLengths, grid };
}

/** Returns the coordinates of a node. */
function nodePoint(network: RailNetwork, node: number): LongitudeLatitude {
  return [network.nodeCoordinates[2 * node] ?? 0, network.nodeCoordinates[2 * node + 1] ?? 0];
}

/** Returns the point on an edge that is the nearest to a station, or null when none is near. */
function snapStation(network: RailNetwork, station: GeoCoordinates): SnappedPoint | null {
  const origin: LongitudeLatitude = [station.longitude, station.latitude];
  const latitudeSpan = snapRadiusMeters / metersPerDegreeLatitude;
  const longitudeSpan =
    snapRadiusMeters / (metersPerDegreeLongitude * Math.cos(station.latitude * (Math.PI / 180)));
  let best: SnappedPoint | null = null;
  let bestDistance = snapRadiusMeters;
  for (
    let column = Math.floor((origin[0] - longitudeSpan) / cellDegrees);
    column <= Math.floor((origin[0] + longitudeSpan) / cellDegrees);
    column += 1
  ) {
    for (
      let row = Math.floor((origin[1] - latitudeSpan) / cellDegrees);
      row <= Math.floor((origin[1] + latitudeSpan) / cellDegrees);
      row += 1
    ) {
      for (const edge of network.grid.get(column * 100_000 + row) ?? []) {
        const first = nodePoint(network, edge[0]);
        const second = nodePoint(network, edge[1]);
        // The projection onto the edge is computed on a flat map around the station.
        const scale = Math.cos(origin[1] * (Math.PI / 180));
        const edgeEast = (second[0] - first[0]) * scale;
        const edgeNorth = second[1] - first[1];
        const stationEast = (origin[0] - first[0]) * scale;
        const stationNorth = origin[1] - first[1];
        const squaredLength = edgeEast * edgeEast + edgeNorth * edgeNorth;
        const fraction =
          squaredLength === 0
            ? 0
            : Math.min(1, Math.max(0, (stationEast * edgeEast + stationNorth * edgeNorth) / squaredLength));
        const point: LongitudeLatitude = [
          first[0] + fraction * (second[0] - first[0]),
          first[1] + fraction * (second[1] - first[1]),
        ];
        const distance = distanceMeters(origin, point);
        if (distance < bestDistance) {
          bestDistance = distance;
          best = { edge, fraction, edgeLength: distanceMeters(first, second), point };
        }
      }
    }
  }
  return best;
}

/** A binary min-heap of nodes ordered by their cost. */
class NodeHeap {
  private readonly costs: number[] = [];
  private readonly nodes: number[] = [];

  get size(): number {
    return this.nodes.length;
  }

  push(node: number, cost: number): void {
    let position = this.nodes.length;
    this.nodes.push(node);
    this.costs.push(cost);
    while (position > 0) {
      const parent = (position - 1) >> 1;
      if ((this.costs[parent] ?? 0) <= cost) {
        break;
      }
      this.move(parent, position);
      position = parent;
    }
    this.nodes[position] = node;
    this.costs[position] = cost;
  }

  /** Removes the node with the lowest cost and returns it with its cost. */
  pop(): [number, number] {
    const node = this.nodes[0] ?? 0;
    const cost = this.costs[0] ?? 0;
    const lastNode = this.nodes.pop() ?? 0;
    const lastCost = this.costs.pop() ?? 0;
    if (this.nodes.length > 0) {
      let position = 0;
      for (;;) {
        let child = 2 * position + 1;
        if (child >= this.nodes.length) {
          break;
        }
        if (child + 1 < this.nodes.length && (this.costs[child + 1] ?? 0) < (this.costs[child] ?? 0)) {
          child += 1;
        }
        if ((this.costs[child] ?? 0) >= lastCost) {
          break;
        }
        this.move(child, position);
        position = child;
      }
      this.nodes[position] = lastNode;
      this.costs[position] = lastCost;
    }
    return [node, cost];
  }

  private move(from: number, to: number): void {
    this.nodes[to] = this.nodes[from] ?? 0;
    this.costs[to] = this.costs[from] ?? 0;
  }
}

/**
 * Returns the points of the shortest path between two snapped points, including both, or null when
 * the path is longer than `maximumLength` meters or does not exist.
 */
function shortestPath(
  network: RailNetwork,
  from: SnappedPoint,
  to: SnappedPoint,
  maximumLength: number,
): LongitudeLatitude[] | null {
  const sameEdge =
    (from.edge[0] === to.edge[0] && from.edge[1] === to.edge[1]) ||
    (from.edge[0] === to.edge[1] && from.edge[1] === to.edge[0]);
  if (sameEdge) {
    return [from.point, to.point];
  }
  // The distance of a node to a snapped point, along the edge that the point is on.
  const ends = (point: SnappedPoint): [number, number][] => [
    [point.edge[0], point.fraction * point.edgeLength],
    [point.edge[1], (1 - point.fraction) * point.edgeLength],
  ];
  const finishCosts = new Map<number, number>(ends(to));
  const costs = new Map<number, number>();
  const previous = new Map<number, number>();
  const heap = new NodeHeap();
  for (const [node, cost] of ends(from)) {
    costs.set(node, cost);
    previous.set(node, -1);
    heap.push(node, cost);
  }
  let bestTotal = maximumLength;
  let bestNode = -1;
  while (heap.size > 0) {
    const [node, cost] = heap.pop();
    if (cost > (costs.get(node) ?? Infinity) || cost >= bestTotal) {
      continue;
    }
    const finish = finishCosts.get(node);
    if (finish !== undefined && cost + finish < bestTotal) {
      bestTotal = cost + finish;
      bestNode = node;
    }
    const nodeNeighbours = network.neighbours[node] ?? [];
    const lengths = network.neighbourLengths[node] ?? [];
    for (let index = 0; index < nodeNeighbours.length; index += 1) {
      const neighbour = nodeNeighbours[index] ?? 0;
      const total = cost + (lengths[index] ?? 0);
      if (total < (costs.get(neighbour) ?? Infinity) && total < bestTotal) {
        costs.set(neighbour, total);
        previous.set(neighbour, node);
        heap.push(neighbour, total);
      }
    }
  }
  if (bestNode === -1) {
    return null;
  }
  const nodes: number[] = [];
  for (let node = bestNode; node !== -1; node = previous.get(node) ?? -1) {
    nodes.push(node);
  }
  nodes.reverse();
  return [from.point, ...nodes.map((node) => nodePoint(network, node)), to.point];
}

/**
 * Returns the points of a line through the given stations that follows the rail network, or null
 * when no pair of consecutive stations could be snapped. The line starts at the first station and
 * ends at the last one. A pair that cannot be snapped gets a straight piece. The line does not
 * visit a station in between, because the station can be some distance from the rail line.
 */
export function snapRidePath(network: RailNetwork, stations: GeoCoordinates[]): LongitudeLatitude[] | null {
  const first = stations[0];
  const last = stations[stations.length - 1];
  if (first === undefined || last === undefined || stations.length < 2) {
    return null;
  }
  const snapped = stations.map((station) => snapStation(network, station));
  const line: LongitudeLatitude[] = [[first.longitude, first.latitude]];
  let anySnapped = false;
  for (let index = 1; index < stations.length; index += 1) {
    const [fromStation, toStation] = [stations[index - 1], stations[index]];
    const [fromSnap, toSnap] = [snapped[index - 1], snapped[index]];
    if (fromStation === undefined || toStation === undefined) {
      continue;
    }
    const straight = distanceMeters(
      [fromStation.longitude, fromStation.latitude],
      [toStation.longitude, toStation.latitude],
    );
    const path =
      fromSnap === null || fromSnap === undefined || toSnap === null || toSnap === undefined
        ? null
        : shortestPath(network, fromSnap, toSnap, detourFactor * straight + detourExtraMeters);
    if (path === null) {
      line.push([toStation.longitude, toStation.latitude]);
      continue;
    }
    anySnapped = true;
    line.push(...path);
    if (index === stations.length - 1) {
      line.push([toStation.longitude, toStation.latitude]);
    }
  }
  return anySnapped ? line : null;
}

/**
 * Fetches the base map file and returns its rail network, or null when the file has no rail lines
 * or cannot be fetched. Train lines then keep their curved shape.
 */
export async function loadRailNetwork(): Promise<RailNetwork | null> {
  try {
    const response = await fetch(basemapAddress());
    if (!response.ok) {
      return null;
    }
    const collection = (await response.json()) as {
      features: { properties: { kind?: string }; geometry: { type: string; coordinates: LongitudeLatitude[][] } }[];
    };
    const rail = collection.features.find((feature) => feature.properties.kind === "rail");
    return rail === undefined ? null : buildRailNetwork(rail.geometry.coordinates);
  } catch {
    return null;
  }
}
