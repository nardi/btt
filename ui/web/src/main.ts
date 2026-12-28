import "@btt/shared/styles/theme.css";
// Marks the document with the theme before the app mounts, so the first paint has its colours.
import "@btt/shared/theme.svelte";

import { mount } from "svelte";

import { type IosContext, setAppFeatures } from "@btt/shared/app-features";
import { preventPageZoom } from "@btt/shared/page-zoom";
import App from "@btt/app-source/App.svelte";

import { backend } from "./backend-client";
import { pairWithBrowser, savePairingCookie } from "./pairing-cookie";
import ReleasedNotice from "./ReleasedNotice.svelte";

const target = document.getElementById("app");
if (target === null) {
  throw new Error("index.html has no #app element");
}

/**
 * Returns where the app runs on an iPhone or iPad. Only Safari on iOS has `navigator.standalone`.
 */
function detectIosContext(): IosContext {
  const isStandalone = (navigator as { standalone?: boolean }).standalone;
  if (isStandalone === undefined) {
    return "NotIos";
  }
  return isStandalone ? "HomeScreen" : "BrowserTab";
}

const synchronization = import.meta.env.VITE_SYNCHRONIZATION !== "false";
const iosContext = detectIosContext();

// The web app has no backend for live prices or the data location. The interface leaves these
// features out.
setAppFeatures({
  livePrices: false,
  dataLocation: false,
  runsInBrowser: true,
  synchronization,
  iosContext,
});

backend.onRelease(() => mount(ReleasedNotice, { target: document.body }));

if (synchronization && iosContext !== "NotIos") {
  const pairing = iosContext === "BrowserTab" ? savePairingCookie() : pairWithBrowser();
  // Without the cookie, the user can still copy the pairing code.
  pairing.catch((error) => console.warn("could not pair with the Home Screen app", error));
}

preventPageZoom();

export default mount(App, { target });
