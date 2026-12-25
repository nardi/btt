// Tests pairing and trip sharing between browsers, with the built web app and a local relay.
//
// `docs/synchronization.md` contains the commands. The app needs a build with these variables:
//
//   VITE_SYNCHRONIZATION=true VITE_RELAY_URLS=ws://127.0.0.1:6969
//
// `BUNDLE_PATH` is the path of a timetable that the example `small_bundle` wrote.
// `BROWSER_PATH` can contain the path of a Chromium browser. Without it, the test starts Chrome.

import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { readFile } from "node:fs/promises";
import { createServer } from "node:http";
import { extname, join } from "node:path";
import { after, before, test } from "node:test";
import { fileURLToPath } from "node:url";
import { zstdCompressSync } from "node:zlib";

import { chromium } from "playwright-core";

const BASE_PATH = "/app/";
const DIST_DIRECTORY = fileURLToPath(new URL("../dist", import.meta.url));
const CONTENT_TYPES = {
  ".css": "text/css",
  ".html": "text/html",
  ".js": "text/javascript",
  ".wasm": "application/wasm",
};

/** The `Cookie` header of each request that had one. */
const receivedCookies = [];

/** The paths of all requests. */
const requestedPaths = [];

/** The browser profiles that already contain the timetable. */
const profilesWithTimetable = new WeakSet();

let server;
let browser;
let appAddress;

/** Returns the timetable files of the website by path. */
async function readTimetableFiles() {
  const bundlePath = process.env.BUNDLE_PATH;
  const bundle = zstdCompressSync(await readFile(bundlePath));
  const entry = JSON.parse(await readFile(bundlePath.replace(/\.bundle$/, ".json"), "utf8"));
  entry.url = "test.bundle.zst";
  entry.size_bytes = bundle.length;
  entry.sha256 = createHash("sha256").update(bundle).digest("hex");
  return new Map([
    ["timetable/test.bundle.zst", bundle],
    ["timetable/timetable.json", JSON.stringify({ bundles: [entry] })],
  ]);
}

before(async () => {
  const timetableFiles = await readTimetableFiles();
  server = createServer(async (request, response) => {
    const path = new URL(request.url, "http://localhost").pathname;
    requestedPaths.push(path);
    if (request.headers.cookie !== undefined) {
      receivedCookies.push(request.headers.cookie);
    }
    const file = path === BASE_PATH ? "index.html" : path.replace(BASE_PATH, "");
    try {
      const contents =
        timetableFiles.get(file) ?? (await readFile(join(DIST_DIRECTORY, file)));
      const contentType = CONTENT_TYPES[extname(file)] ?? "application/octet-stream";
      response.writeHead(200, { "Content-Type": contentType }).end(contents);
    } catch {
      response.writeHead(404).end();
    }
  });
  await new Promise((resolve) => server.listen(0, "localhost", resolve));
  appAddress = `http://localhost:${server.address().port}${BASE_PATH}`;
  const executablePath = process.env.BROWSER_PATH;
  browser = await chromium.launch(executablePath ? { executablePath } : { channel: "chrome" });
});

after(async () => {
  await browser?.close();
  server?.close();
});

/** Opens a browser profile. `standalone` is the value of `navigator.standalone` on iOS. */
async function openProfile({ standalone, ...options } = {}) {
  const context = await browser.newContext(options);
  context.setDefaultTimeout(8_000);
  if (standalone !== undefined) {
    await context.addInitScript((value) => {
      Object.defineProperty(navigator, "standalone", { value });
    }, standalone);
  }
  return context;
}

/** Opens the app in a new tab, and downloads the timetable if the profile does not have it. */
async function openApp(context, fragment = "") {
  const page = await context.newPage();
  page.on("pageerror", (error) => console.error("page error:", error));
  await page.goto(appAddress + fragment);
  await newTripField(page).or(tripName(page)).first().waitFor();
  if (!profilesWithTimetable.has(context)) {
    profilesWithTimetable.add(context);
    // The dialog that confirms the pairing can cover this button, so the click has no position.
    await page.getByRole("button", { name: /^Download [0-9.]+ MB/ }).dispatchEvent("click");
  }
  return page;
}

/** Returns the field with the name of the open trip. */
function tripName(page) {
  return page.getByLabel("Trip name");
}

/** Returns the field that only the trip list has. */
function newTripField(page) {
  return page.getByPlaceholder("Name of a new trip");
}

/** Creates a trip, which the app then opens. */
async function createTrip(page, name) {
  await newTripField(page).fill(name);
  await page.keyboard.press("Enter");
  await tripName(page).waitFor();
}

/** Changes the name of the open trip. */
async function renameTrip(page, name) {
  await tripName(page).fill(name);
  await tripName(page).press("Enter");
}

/** Waits until the open trip has a name. */
async function waitForTripName(page, name) {
  await page.waitForFunction(
    (expected) => document.querySelector('[aria-label="Trip name"]')?.value === expected,
    name,
  );
}

/** Returns to the trip list. */
async function closeTrip(page) {
  await page.getByRole("button", { name: "Trips", exact: true }).click();
}

/** Returns the fragment of the pairing link of a device, after the upload of its trips. */
async function createPairingFragment(page, deviceName) {
  await page.getByRole("button", { name: "Pair a device" }).click();
  await page.getByLabel("Name of this device").fill(deviceName);
  await page.getByRole("button", { name: "Show pairing code" }).click();
  const link = await page.getByLabel("Pairing code", { exact: true }).inputValue();
  await page.getByText("Ready to pair.").waitFor();
  await page.getByRole("button", { name: "Close" }).click();
  return new URL(link).hash;
}

/** Waits until the dialog with the paired devices lists exactly one device with a name. */
async function waitForPairedDevice(page, deviceName) {
  await page.getByRole("button", { name: "Paired devices" }).click();
  const devices = page.getByRole("list", { name: "Paired with" }).getByRole("listitem");
  await devices.filter({ hasText: deviceName }).waitFor();
  assert.equal(await devices.count(), 1);
  await page.getByRole("button", { name: "Close" }).click();
}

/** Returns the fragment of a link that shares the open trip, after the upload of the trip. */
async function createTripFragment(page, label) {
  await page.getByRole("button", { name: "Share", exact: true }).click();
  await page.getByRole("button", { name: label }).click();
  const link = await page.getByLabel(label, { exact: true }).inputValue();
  await page.getByText("The link is ready.").waitFor();
  await page.getByRole("dialog").getByRole("button", { name: "Close" }).click();
  return new URL(link).hash;
}

test("Paired devices show the same trips and keep the connection after a restart", async () => {
  const first = await openProfile();
  const second = await openProfile();
  const firstPage = await openApp(first);
  await createTrip(firstPage, "Alps");
  await closeTrip(firstPage);
  const fragment = await createPairingFragment(firstPage, "Laptop");

  let secondPage = await openApp(second, fragment);
  assert.equal(new URL(secondPage.url()).hash, "");
  // The app suggests a name, which the user can change.
  const deviceName = secondPage.getByLabel("Name of this device");
  assert.match(await deviceName.inputValue(), / on /);
  await deviceName.fill("Phone");
  await secondPage.getByRole("button", { name: "Pair", exact: true }).click();
  await secondPage.getByText("Created by you (Laptop) · Last edited by you (Laptop),").waitFor();
  await waitForPairedDevice(firstPage, "Phone");
  await waitForPairedDevice(secondPage, "Laptop");
  await secondPage.getByText("Alps").click();
  await renameTrip(secondPage, "Alps by night train");
  await firstPage.getByText("Alps by night train").waitFor();
  await firstPage.getByText("Created by you · Last edited by you (Phone),").waitFor();

  await secondPage.close();
  await firstPage.getByText("Alps by night train").click();
  await renameTrip(firstPage, "Alps in winter");
  secondPage = await openApp(second);
  await secondPage.getByText("Alps in winter").waitFor();
  await first.close();
  await second.close();
});

test("An unpaired device keeps its trips and receives no changes until it is paired again", async () => {
  const first = await openProfile();
  const second = await openProfile();
  const firstPage = await openApp(first);
  await createTrip(firstPage, "Greece");
  await closeTrip(firstPage);
  const oldFragment = await createPairingFragment(firstPage, "Laptop");
  let secondPage = await openApp(second, oldFragment);
  await secondPage.getByLabel("Name of this device").fill("Phone");
  await secondPage.getByRole("button", { name: "Pair", exact: true }).click();
  await secondPage.getByText("Greece").waitFor();
  await waitForPairedDevice(firstPage, "Phone");

  await firstPage.getByRole("button", { name: "Paired devices" }).click();
  await firstPage.getByRole("button", { name: "Unpair Phone" }).click();
  await firstPage.getByRole("button", { name: "Unpair Phone" }).click();
  await firstPage.getByRole("button", { name: "Unpair Phone" }).waitFor({ state: "detached" });
  await firstPage.getByRole("button", { name: "Close" }).click();
  // The button has this name only while no device is paired.
  await secondPage.getByRole("button", { name: "Pair a device" }).waitFor();
  await firstPage.getByText("Greece").click();
  await renameTrip(firstPage, "Greece by ferry");
  await closeTrip(firstPage);
  await secondPage.getByText("Greece", { exact: true }).waitFor();

  const fragment = await createPairingFragment(firstPage, "Laptop");
  assert.notEqual(fragment, oldFragment);
  await secondPage.close();
  secondPage = await openApp(second, fragment);
  await secondPage.getByLabel("Name of this device").fill("Phone");
  await secondPage.getByRole("button", { name: "Pair", exact: true }).click();
  await secondPage.getByText("Greece by ferry").waitFor();
  await waitForPairedDevice(firstPage, "Phone");
  await first.close();
  await second.close();
});

test("The receiver of an edit link can edit, and the owner can delete for everyone", async () => {
  const owner = await openProfile();
  const receiver = await openProfile();
  const ownerPage = await openApp(owner);
  await createTrip(ownerPage, "Norway");
  const fragment = await createTripFragment(ownerPage, "Link for editing");

  const receiverPage = await openApp(receiver, fragment);
  await waitForTripName(receiverPage, "Norway");
  await renameTrip(receiverPage, "Norway and Sweden");
  await waitForTripName(ownerPage, "Norway and Sweden");
  // Both editors show the same last edit.
  await ownerPage.getByText("Last edited by someone,").waitFor();
  await receiverPage.getByText("Last edited by you,").waitFor();
  await renameTrip(ownerPage, "Norway by train");
  await ownerPage.getByText("Last edited by you,").waitFor();
  await receiverPage.getByText("Last edited by someone,").waitFor();

  await ownerPage.getByRole("button", { name: "Share", exact: true }).click();
  const deleteButton = ownerPage.getByRole("button", { name: "Delete for everyone" });
  await deleteButton.click();
  await deleteButton.click();
  await newTripField(ownerPage).waitFor();
  await receiverPage.getByText("The open trip was deleted.").waitFor();
  await owner.close();
  await receiver.close();
});

test("The receiver of a view link sees changes and can only edit a copy", async () => {
  const owner = await openProfile();
  const receiver = await openProfile();
  const ownerPage = await openApp(owner);
  await createTrip(ownerPage, "Spain");
  const fragment = await createTripFragment(ownerPage, "Link for viewing");

  const receiverPage = await openApp(receiver, fragment);
  await waitForTripName(receiverPage, "Spain");
  assert.equal(await tripName(receiverPage).getAttribute("readonly"), "");
  await renameTrip(ownerPage, "Spain and Portugal");
  await waitForTripName(receiverPage, "Spain and Portugal");

  await receiverPage.getByRole("button", { name: "Save a private copy" }).click();
  await receiverPage.getByText("You can only view this trip.").waitFor({ state: "detached" });
  await tripName(receiverPage).waitFor();
  assert.equal(await tripName(receiverPage).getAttribute("readonly"), null);
  await owner.close();
  await receiver.close();
});

test("The app on the Home Screen reads the pairing cookie of the browser", async () => {
  const tab = await openProfile({ standalone: false });
  const tabPage = await openApp(tab);
  await createTrip(tabPage, "Italy");
  await closeTrip(tabPage);
  await tabPage.getByRole("button", { name: "Connect" }).click();
  await tabPage.getByText("Your trips are ready.").waitFor();

  // iOS copies only the cookies to the app on the Home Screen.
  const { cookies } = await tab.storageState();
  assert.equal(cookies.length, 1);
  const installed = await openProfile({ standalone: true, storageState: { cookies, origins: [] } });
  const installedPage = await openApp(installed);
  await installedPage.getByText("Italy").waitFor();
  assert.equal((await installed.storageState()).cookies.length, 0);

  assert.deepEqual(receivedCookies, []);
  assert.ok(!requestedPaths.some((path) => path.startsWith(`${BASE_PATH}pairing/`)));
  await tab.close();
  await installed.close();
});

test("Only the newest tab runs the backend", async () => {
  const context = await openProfile();
  const firstPage = await openApp(context);
  await createTrip(firstPage, "Poland");
  await renameTrip(firstPage, "Poland by train");
  const secondPage = await openApp(context);
  await secondPage.getByText("Poland by train").waitFor();
  await firstPage.getByText("BigTrainTrip is open in another tab").waitFor();
  await firstPage.getByRole("button", { name: "Use here" }).click();
  await firstPage.getByText("Poland by train").waitFor();
  await secondPage.getByText("BigTrainTrip is open in another tab").waitFor();
  await context.close();
});
