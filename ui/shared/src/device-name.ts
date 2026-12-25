// The name that the app proposes for a device, which paired devices show in their lists.

import { appFeatures } from "./app-features";

/** The names of the systems, with the text that each one has in the user agent of a browser. */
const SYSTEMS: readonly (readonly [RegExp, string])[] = [
  [/iPhone/, "iPhone"],
  [/iPad/, "iPad"],
  [/Android/, "Android"],
  [/Windows/, "Windows"],
  [/Macintosh/, "Mac"],
  [/CrOS/, "Chromebook"],
  [/Linux/, "Linux"],
];

/**
 * The names of the browsers, with the text that each one has in its user agent. The user agent of
 * most browsers also contains "Chrome" or "Safari", so those two are last.
 */
const BROWSERS: readonly (readonly [RegExp, string])[] = [
  [/Edg/, "Edge"],
  [/OPR/, "Opera"],
  [/Firefox|FxiOS/, "Firefox"],
  [/Chrome|CriOS/, "Chrome"],
  [/Safari/, "Safari"],
];

/** Returns the name of the first pattern that a text matches, or `null`. */
function findName(text: string, names: readonly (readonly [RegExp, string])[]): string | null {
  return names.find(([pattern]) => pattern.test(text))?.[1] ?? null;
}

/** The facts about the browser or the app that `suggestDeviceName` uses. */
export interface DeviceFacts {
  userAgent: string;
  /** The number of fingers that the screen can detect. */
  maxTouchPoints: number;
  /** Whether the app runs in a tab of a browser, and not as an installed app. */
  isBrowserTab: boolean;
}

/**
 * Returns a name such as "Safari on iPhone", or "BigTrainTrip on Mac" for an installed app. The two
 * have separate data, so one phone can be in the list of paired devices twice.
 */
export function suggestDeviceName({
  userAgent,
  maxTouchPoints,
  isBrowserTab,
}: DeviceFacts): string {
  const system = findName(userAgent, SYSTEMS);
  // Safari on an iPad sends the user agent of a Mac, and a Mac has no touch screen.
  const device = system === "Mac" && maxTouchPoints > 1 ? "iPad" : system;
  const program = isBrowserTab ? (findName(userAgent, BROWSERS) ?? "Browser") : "BigTrainTrip";
  return device === null ? program : `${program} on ${device}`;
}

/** Returns the suggested name for the device that runs this code. */
export function suggestedDeviceName(): string {
  const { runsInBrowser, iosContext } = appFeatures();
  return suggestDeviceName({
    userAgent: navigator.userAgent,
    maxTouchPoints: navigator.maxTouchPoints,
    isBrowserTab: runsInBrowser && iosContext !== "HomeScreen",
  });
}
