import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

import type { StyleSpecification } from "maplibre-gl";

import lightStyle from "./map-styles/light.json";
import darkStyle from "./map-styles/dark.json";
import { withOfflineBasemap } from "./offline-basemap";

const palette = { water: "#000", land: "#fff", border: "#888", rail: "#666", text: "#444", halo: "#fff" };

/** The features of the data file that the offline base map draws. */
const basemap = JSON.parse(
  readFileSync(new URL("./map-data/basemap.geojson", import.meta.url), "utf8"),
) as { features: { properties: { kind: string; name?: string }; geometry: { type: string } }[] };

describe("offline base map data", () => {
  it("has land, lakes, borders, rail lines, cities and the land of the world", () => {
    const kinds = new Set(basemap.features.map((feature) => feature.properties.kind));
    expect([...kinds].sort()).toEqual(["border", "city", "lake", "land", "rail", "world-lake", "world-land"]);
  });

  it("has world land only outside the box of the detailed data", () => {
    const [west, south, east, north] = [-25, 34, 45, 72];
    const overlap = 0.1;
    for (const feature of basemap.features.filter((candidate) => candidate.properties.kind === "world-land")) {
      const polygons = (feature.geometry as unknown as { coordinates: [number, number][][][] }).coordinates;
      for (const [ring] of polygons) {
        const inside = ring!.filter(
          ([longitude, latitude]) =>
            longitude > west + overlap + 1e-6 &&
            longitude < east - overlap - 1e-6 &&
            latitude > south + overlap + 1e-6 &&
            latitude < north - overlap - 1e-6,
        );
        expect(inside).toEqual([]);
      }
    }
  });

  it("has Vienna among the cities", () => {
    const names = basemap.features
      .filter((feature) => feature.properties.kind === "city")
      .map((feature) => feature.properties.name);
    expect(names).toContain("Vienna");
  });
});

describe("map style", () => {
  for (const [theme, online] of [["light", lightStyle], ["dark", darkStyle]] as const) {
    it(`draws the offline layers under the online layers in the ${theme} theme`, () => {
      const style = withOfflineBasemap(online as unknown as StyleSpecification, palette);
      const ids = style.layers.map((layer) => layer.id);
      expect(ids[0]).toBe("background");
      expect(ids.slice(1, 8)).toEqual([
        "offline-sea",
        "offline-world-land",
        "offline-world-lake",
        "offline-land",
        "offline-lake",
        "offline-border",
        "offline-rail",
      ]);
      expect(ids).toContain("rail-overview");
      expect(ids).not.toContain("road-major");
      expect(ids.indexOf("water")).toBeGreaterThan(ids.indexOf("offline-border"));
      expect(ids[ids.length - 1]).toBe("offline-city");
      expect(Object.keys(style.sources)).toEqual(["openmaptiles", "offline-basemap"]);
    });
  }
});
