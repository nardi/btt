import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import { buildRailNetwork, type LongitudeLatitude, snapRidePath } from "./rail-snap";

function station(longitude: number, latitude: number) {
  return { longitude, latitude };
}

function pathLength(points: LongitudeLatitude[]): number {
  let total = 0;
  for (let index = 1; index < points.length; index += 1) {
    const [east, north] = [
      (points[index]![0] - points[index - 1]![0]) * 111_320 * Math.cos((points[index]![1] * Math.PI) / 180),
      (points[index]![1] - points[index - 1]![1]) * 110_574,
    ];
    total += Math.hypot(east, north);
  }
  return total;
}

describe("snapRidePath on a synthetic network", () => {
  // An L-shaped line with a branch that starts at the corner.
  const network = buildRailNetwork([
    [
      [10, 50],
      [10.2, 50],
      [10.2, 50.2],
    ],
    [
      [10.2, 50],
      [10.4, 50],
    ],
  ]);

  it("follows the corner of a line instead of the straight connection", () => {
    const line = snapRidePath(network, [station(10, 50.001), station(10.2, 50.2)])!;
    expect(line[0]).toEqual([10, 50.001]);
    expect(line.at(-1)).toEqual([10.2, 50.2]);
    expect(line).toContainEqual([10.2, 50]);
  });

  it("follows a branch through the junction", () => {
    const line = snapRidePath(network, [station(10.4, 50), station(10.2, 50.2)])!;
    expect(line).toContainEqual([10.2, 50]);
  });

  it("returns null when no station is near a rail line", () => {
    expect(snapRidePath(network, [station(20, 40), station(20.1, 40.1)])).toBeNull();
  });

  it("returns null for fewer than two stations", () => {
    expect(snapRidePath(network, [station(10, 50)])).toBeNull();
  });
});

describe("snapRidePath on the stored rail lines", () => {
  const basemap = JSON.parse(readFileSync(new URL("./map-data/basemap.geojson", import.meta.url), "utf8"));
  const rail = basemap.features.find((feature: { properties: { kind: string } }) => feature.properties.kind === "rail");
  const network = buildRailNetwork(rail.geometry.coordinates);

  it.each([
    ["Vienna to Salzburg", station(16.376, 48.185), station(13.046, 47.813)],
    ["Munich to Nuremberg", station(11.56, 48.14), station(11.083, 49.446)],
    ["Paris to Lyon", station(2.373, 48.844), station(4.86, 45.76)],
  ])("snaps %s to a line that is not much longer than the straight distance", (_name, from, to) => {
    const line = snapRidePath(network, [from, to])!;
    expect(line).not.toBeNull();
    const straight = pathLength([
      [from.longitude, from.latitude],
      [to.longitude, to.latitude],
    ]);
    expect(pathLength(line)).toBeGreaterThan(straight * 0.99);
    expect(pathLength(line)).toBeLessThan(straight * 1.4);
    // The line has more points than the two stations, so it follows the stored lines.
    expect(line.length).toBeGreaterThan(5);
  });
});
