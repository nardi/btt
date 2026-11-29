import { describe, expect, it } from "vitest";

import {
  centreOf,
  contentOpacity,
  emergeStyle,
  placementOnto,
  slideDirection,
  staggerDelay,
} from "./motion";

describe("staggerDelay", () => {
  it("delays each row by 50 ms", () => {
    expect(staggerDelay(0)).toBe(0);
    expect(staggerDelay(1)).toBe(50);
    expect(staggerDelay(3)).toBe(150);
  });

  it("stops at 400 ms so a long trip does not animate for long", () => {
    expect(staggerDelay(8)).toBe(400);
    expect(staggerDelay(40)).toBe(400);
  });

  it("never delays by a negative time", () => {
    expect(staggerDelay(-1)).toBe(0);
  });
});

describe("slideDirection", () => {
  const order = ["setup", "planning", "tickets"];

  it("slides forward to a later screen", () => {
    expect(slideDirection(order, "setup", "tickets")).toBe(1);
  });

  it("slides backward to an earlier screen", () => {
    expect(slideDirection(order, "tickets", "planning")).toBe(-1);
  });

  it("slides forward when the screen is the same", () => {
    expect(slideDirection(order, "planning", "planning")).toBe(1);
  });
});

describe("placementOnto", () => {
  it("moves and scales the box onto the trigger", () => {
    const box = { left: 100, top: 200, width: 300, height: 400 };
    const trigger = { left: 20, top: 40, width: 60, height: 20 };
    expect(placementOnto(box, trigger)).toEqual({ x: -80, y: -160, scaleX: 0.2, scaleY: 0.05 });
  });

  it("keeps the scale of a box with no size", () => {
    const box = { left: 0, top: 0, width: 0, height: 0 };
    const trigger = { left: 0, top: 0, width: 10, height: 10 };
    expect(placementOnto(box, trigger)).toMatchObject({ scaleX: 1, scaleY: 1 });
  });
});

describe("centreOf", () => {
  it("returns a smaller box with the same centre", () => {
    expect(centreOf({ left: 0, top: 0, width: 100, height: 50 }, 0.2)).toEqual({
      left: 40,
      top: 20,
      width: 20,
      height: 10,
    });
  });
});

describe("emergeStyle", () => {
  const start = { x: -80, y: -160, scaleX: 0.2, scaleY: 0.05 };

  it("puts the box on the trigger with hidden content at the start", () => {
    const style = emergeStyle(start, 12, 10, 0);
    expect(style).toContain("translate(-80px, -160px) scale(0.2, 0.05)");
    expect(style).toContain("border-radius: 50px / 200px");
    expect(style).toContain("--emerge-content-opacity: 0");
  });

  it("puts the box in its own place with visible content at the end", () => {
    const style = emergeStyle(start, 12, 10, 1);
    expect(style).toContain("translate(0px, 0px) scale(1, 1)");
    expect(style).toContain("border-radius: 12px / 12px");
    expect(style).toContain("--emerge-content-opacity: 1");
  });
});

describe("contentOpacity", () => {
  it("keeps the content hidden until the part has the given fraction of its height", () => {
    expect(contentOpacity(0.5, 0.8)).toBe(0);
    expect(contentOpacity(0.9, 0.8)).toBeCloseTo(0.5);
    expect(contentOpacity(1, 0.8)).toBe(1);
  });
});
