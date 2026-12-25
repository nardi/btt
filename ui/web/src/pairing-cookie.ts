// Pairs the browser with the app on the Home Screen of an iPhone or iPad.
//
// iOS gives an app on the Home Screen its own storage. When the user installs the app, iOS copies
// only the cookies of the website. The browser tab therefore writes its pairing link to a cookie,
// and the installed app reads it at its first start.
//
// A cookie is normally part of each request to its path. The cookie has a path that no request to
// the server uses. The installed app opens this path in an iframe, and a service worker answers
// that request.

import { suggestedDeviceName } from "@btt/shared/device-name";

import { backend } from "./backend-client";

const COOKIE_NAME = "pairing";
const COOKIE_PATH = `${import.meta.env.BASE_URL}pairing/`;

/** Safari keeps a cookie that a script created for at most seven days. */
const COOKIE_LIFETIME_SECONDS = 7 * 24 * 60 * 60;

/** Writes the cookie. A lifetime of zero deletes it. */
function writeCookie(target: Document, value: string, lifetimeSeconds: number): void {
  target.cookie =
    `${COOKIE_NAME}=${encodeURIComponent(value)}; Path=${COOKIE_PATH}; Secure; ` +
    `SameSite=Strict; Max-Age=${lifetimeSeconds}`;
}

/** Saves the pairing link for an app that the user installs later. Sends nothing to a relay. */
export async function savePairingCookie(): Promise<void> {
  const link = await backend.invoke<string | null>("web_prepare_pairing_link", {});
  if (link !== null) {
    writeCookie(document, link, COOKIE_LIFETIME_SECONDS);
  }
}

/** Waits until a service worker can answer requests. */
async function waitForActivation(registration: ServiceWorkerRegistration): Promise<void> {
  const worker = registration.installing ?? registration.waiting ?? registration.active;
  if (worker === null) {
    throw new Error("the service worker did not start");
  }
  await new Promise<void>((resolve, reject) => {
    const check = (): void => {
      if (worker.state === "activated") {
        resolve();
      } else if (worker.state === "redundant") {
        reject(new Error("the service worker stopped"));
      }
    };
    worker.addEventListener("statechange", check);
    check();
  });
}

/** Opens the page of the service worker in a hidden iframe. */
async function openCookiePage(): Promise<HTMLIFrameElement> {
  const frame = document.createElement("iframe");
  frame.hidden = true;
  frame.src = COOKIE_PATH;
  await new Promise<void>((resolve) => {
    frame.addEventListener("load", () => resolve(), { once: true });
    document.body.append(frame);
  });
  return frame;
}

/** Reads the pairing link that the browser left, and deletes the cookie. */
export async function takePairingCookie(): Promise<string | null> {
  const registration = await navigator.serviceWorker.register(
    `${import.meta.env.BASE_URL}pairing-worker.js`,
    { scope: COOKIE_PATH },
  );
  await waitForActivation(registration);
  const frame = await openCookiePage();
  try {
    const target = frame.contentDocument;
    const prefix = `${COOKIE_NAME}=`;
    const cookie = target?.cookie.split("; ").find((entry) => entry.startsWith(prefix));
    if (target === null || cookie === undefined) {
      return null;
    }
    writeCookie(target, "", 0);
    return decodeURIComponent(cookie.slice(prefix.length));
  } finally {
    frame.remove();
  }
}

/** Pairs the installed app with the browser if the browser left a cookie. */
export async function pairWithBrowser(): Promise<void> {
  const link = await takePairingCookie();
  if (link !== null) {
    await backend.invoke("accept_invitation", { link, deviceName: suggestedDeviceName() });
  }
}
