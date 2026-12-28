import { describe, expect, it } from "vitest";

import {
  dailyTimeWindow,
  dateInZone,
  formatDailyTimeWindow,
  formatDistance,
  formatDuration,
  formatStationWay,
  explainStationWay,
  formatTimeInZone,
  parseMinutesOfDay,
} from "./format";

describe("daily time windows", () => {
  it("crosses midnight when the end comes before the start", () => {
    expect(dailyTimeWindow(22 * 60, 60)).toEqual({ start: 1320, length: 180 });
    expect(formatDailyTimeWindow({ start: 1320, length: 180 })).toBe("22:00–01:00");
  });

  it("covers the whole day when start and end are equal", () => {
    expect(dailyTimeWindow(300, 300).length).toBe(1440);
    expect(formatDailyTimeWindow({ start: 300, length: 1440 })).toBe("any time");
  });
});

describe("parseMinutesOfDay", () => {
  it("accepts valid times and rejects others", () => {
    expect(parseMinutesOfDay("07:30")).toBe(450);
    expect(parseMinutesOfDay("24:00")).toBeNull();
    expect(parseMinutesOfDay("noon")).toBeNull();
  });

  it("reads a time without a colon, as a numeric keyboard types it", () => {
    expect(parseMinutesOfDay("9")).toBe(540);
    expect(parseMinutesOfDay("21")).toBe(1260);
    expect(parseMinutesOfDay("930")).toBe(570);
    expect(parseMinutesOfDay("0930")).toBe(570);
    expect(parseMinutesOfDay("21.30")).toBe(1290);
    expect(parseMinutesOfDay("960")).toBeNull();
    expect(parseMinutesOfDay("25")).toBeNull();
    expect(parseMinutesOfDay("12345")).toBeNull();
  });
});

describe("formatDuration", () => {
  it("drops empty parts", () => {
    expect(formatDuration(45)).toBe("45 min");
    expect(formatDuration(120)).toBe("2 h");
    expect(formatDuration(448)).toBe("7 h 28 min");
  });
});

describe("formatTimeInZone", () => {
  it("shows the station's local clock", () => {
    // 2026-10-01 06:00 UTC is 08:00 in Amsterdam and 07:00 in London.
    const moment = Date.UTC(2026, 9, 1, 6, 0) / 60_000;
    expect(formatTimeInZone(moment, "Europe/Amsterdam")).toBe("08:00");
    expect(formatTimeInZone(moment, "Europe/London")).toBe("07:00");
  });
});

describe("dateInZone", () => {
  it("takes the date of the local clock", () => {
    // 2026-11-20 23:30 UTC is already 21 November in Rome.
    const moment = Date.UTC(2026, 10, 20, 23, 30) / 60_000;
    expect(dateInZone(moment, "Europe/Rome")).toBe("2026-11-21");
    expect(dateInZone(moment, "Europe/London")).toBe("2026-11-20");
  });
});

describe("formatDistance", () => {
  it("uses meters below a kilometer and drops needless decimals", () => {
    expect(formatDistance(800)).toBe("800 m");
    expect(formatDistance(2500)).toBe("2.5 km");
    expect(formatDistance(5000)).toBe("5 km");
    expect(formatDistance(12_400)).toBe("12 km");
  });
});

describe("formatStationWay", () => {
  it("names the assumed mode and marks the time as an estimate", () => {
    const walk = { duration: 6, distance_meters: 450, mode: "Walk" } as const;
    const localTransport = { duration: 25, distance_meters: 2500, mode: "LocalTransport" } as const;
    expect(formatStationWay(walk, "Amsterdam Lelylaan")).toBe("about 6 min walk to Amsterdam Lelylaan");
    expect(formatStationWay(localTransport, "Berlin Ostbahnhof")).toBe(
      "about 25 min by local transport to Berlin Ostbahnhof",
    );
    expect(explainStationWay(localTransport)).toContain("straight-line distance of 2.5 km");
  });
});
