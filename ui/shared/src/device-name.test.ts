import { describe, expect, it } from "vitest";

import { suggestDeviceName } from "./device-name";

const MAC_SAFARI =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Safari/605.1.15";
const WINDOWS_EDGE =
  "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36 Edg/130.0.0.0";
const IPHONE_SAFARI =
  "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
const ANDROID_CHROME =
  "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Mobile Safari/537.36";

describe("the suggested name of a device", () => {
  it.each([
    [MAC_SAFARI, 0, "Safari on Mac"],
    [MAC_SAFARI, 5, "Safari on iPad"],
    [WINDOWS_EDGE, 0, "Edge on Windows"],
    [IPHONE_SAFARI, 5, "Safari on iPhone"],
    [ANDROID_CHROME, 5, "Chrome on Android"],
    ["unknown", 0, "Browser"],
  ])("contains the browser and the system", (userAgent, maxTouchPoints, name) => {
    expect(suggestDeviceName({ userAgent, maxTouchPoints, isBrowserTab: true })).toBe(name);
  });

  it("differs between an installed app and a browser tab", () => {
    const facts = { userAgent: IPHONE_SAFARI, maxTouchPoints: 5, isBrowserTab: false };
    expect(suggestDeviceName(facts)).toBe("BigTrainTrip on iPhone");
  });
});
