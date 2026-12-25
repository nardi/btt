// The features that differ between the desktop app and the web app.

/**
 * Where the app runs on an iPhone or iPad. An app on the Home Screen has other storage than the
 * browser.
 */
export type IosContext = "NotIos" | "BrowserTab" | "HomeScreen";

/** The features that only some builds of the app have. */
export interface AppFeatures {
  /**
   * Whether the app looks up live prices on booking sites. Booking sites do not accept requests
   * from a web page, so the web app shows estimates only.
   */
  livePrices: boolean;
  /** Whether the traveller can choose where the app keeps its data, which is portable mode. */
  dataLocation: boolean;
  /**
   * Whether the app runs in a browser. The browser stores the data, and a saved file goes to the
   * downloads of the browser.
   */
  runsInBrowser: boolean;
  /** Whether the app shows the dialogs that pair devices and share trips through relays. */
  synchronization: boolean;
  /** Where the app runs on an iPhone or iPad. */
  iosContext: IosContext;
}

/** The features of the desktop app. */
const desktopFeatures: AppFeatures = {
  livePrices: true,
  dataLocation: true,
  runsInBrowser: false,
  synchronization: false,
  iosContext: "NotIos",
};

let currentFeatures: AppFeatures = desktopFeatures;

/** Returns the features of this build. */
export function appFeatures(): AppFeatures {
  return currentFeatures;
}

/** Sets the features of this build. Call it once, before the app mounts. */
export function setAppFeatures(features: Partial<AppFeatures>): void {
  currentFeatures = { ...desktopFeatures, ...features };
}
