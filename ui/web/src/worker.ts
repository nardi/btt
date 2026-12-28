// Runs the backend. The page sends commands here, and this worker passes them to the
// WebAssembly module. It also does what needs the network or the browser: it downloads the
// timetable, looks up places and keeps the trips in IndexedDB.

import { decompress } from "fzstd";

import { acquireBackendLock } from "./backend-lock";
import { RelayConnections } from "./relays";
import { StateWriter } from "./state-writer";
import init, * as backend from "./wasm/btt_web.js";
import {
  deleteLegsOutside,
  loadBundle,
  loadLegs,
  loadState,
  saveBundle,
  saveLeg,
  saveState,
} from "./storage";

/** A command from the page. */
interface CommandRequest {
  id: number;
  command: string;
  /** The arguments as JSON. */
  args: string;
}

/** Where the site keeps the manifest of the timetables, beside the app. */
const MANIFEST_URL = new URL(`${import.meta.env.BASE_URL}timetable/timetable.json`, self.location.origin);

/** Language for the names of places. */
const LANGUAGE = "en";

/** The Photon service allows one request per second. */
const PHOTON_INTERVAL_MILLISECONDS = 1100;

/** Prefix of the text that stands for a channel in the arguments of a command. */
const CHANNEL_PREFIX = "__CHANNEL__:";

/** The manifest as the server last sent it. */
let manifestText: string | undefined;

/** Saves the state, and then lets the backend send the saved changes to the relays. */
const stateWriter = new StateWriter(saveState, (changeCount) => backend.confirm_state(changeCount));

/** The connections to the relays, or `null` before the backend started. */
let relays: RelayConnections | null = null;

/** The timer for the next delayed upload or status. */
let sessionTimer: ReturnType<typeof setTimeout> | undefined;

/** Lets the backend run its session timer after `delay` milliseconds. */
function setSessionTimer(delay: number | undefined): void {
  clearTimeout(sessionTimer);
  if (delay !== undefined) {
    sessionTimer = setTimeout(() => backend.run_session_timer(), delay);
  }
}

/** A reply to the page. */
function reply(message: object): void {
  self.postMessage(message);
}

/** Sends a message to a channel of the page. */
function sendToChannel(channelId: number, json: string): void {
  reply({ kind: "channel", channelId, json });
}

/** Tells the page that another tab runs the backend, and ends this worker. */
function stopWorker(): void {
  reply({ kind: "released" });
  self.close();
}

/** Takes the backend lock, loads the module and returns the state that the last visit saved. */
async function readStoredState(): Promise<string | undefined> {
  await acquireBackendLock(
    async () => {
      await stateWriter.finish();
      stopWorker();
    },
    () => {
      stateWriter.stop();
      stopWorker();
    },
  );
  await init();
  return loadState();
}

/** Whether the backend has started, so it holds newer trips than the stored state. */
let isBackendStarted = false;

/** Starts the backend with the stored state, and loads the stored timetable. */
async function start(state: string | undefined): Promise<void> {
  // The backend blocks the worker for more than a second while it starts and while it installs
  // the timetable. This pause lets `listTrips` answer the first request of the page before that.
  await new Promise((resolve) => setTimeout(resolve, 0));
  backend.start(
    sendToChannel,
    (json: string, changeCount: number) => stateWriter.save(json, changeCount),
    (name: string, contents: string | Uint8Array) => reply({ kind: "file", name, contents }),
    (namespace: string, key: string, json: string) =>
      void saveLeg(namespace, key, json).catch((error) =>
        console.warn("could not save a planned leg", error),
      ),
    (relay: number, message: string) => relays?.send(relay, message),
    setSessionTimer,
    state,
  );
  isBackendStarted = true;
  const developmentUrls = import.meta.env.VITE_RELAY_URLS;
  relays = new RelayConnections(backend, developmentUrls?.split(",") ?? backend.relay_urls());
  relays.update();
  const bundle = await loadBundle();
  if (bundle !== undefined) {
    try {
      await activateBundle(bundle.bytes);
    } catch (error) {
      console.warn("the stored timetable does not load", error);
    }
  }
}

/** Makes the planner use a timetable bundle, and loads the planned legs that belong to it. */
async function activateBundle(bytes: Uint8Array): Promise<void> {
  backend.install_bundle(bytes);
  const namespace = backend.leg_cache_namespace();
  await deleteLegsOutside(namespace);
  backend.load_leg_results(JSON.stringify(await loadLegs(namespace)));
}

const storedState = readStoredState();
const started = storedState.then(start);

/** Returns the trip list. Unlike the other commands, it does not wait for `started`. */
async function listTrips(): Promise<string> {
  const state = await storedState;
  return isBackendStarted
    ? backend.invoke("list_trips", "{}")
    : backend.list_stored_trips(state);
}

/** An error that the page shows as the failure of a timetable download. */
function timetableFailure(message: string): string {
  return JSON.stringify({ Timetable: { message } });
}

/** Returns the timetable status as the backend sees it. */
async function timetableStatus(): Promise<string> {
  return backend.invoke("timetable_status", "{}");
}

/** Asks the server for the manifest of the timetables. */
async function checkTimetable(): Promise<string> {
  try {
    const response = await fetch(MANIFEST_URL, { cache: "no-cache" });
    if (!response.ok) {
      throw new Error(`the server answered ${response.status}`);
    }
    manifestText = await response.text();
    backend.record_manifest(manifestText, undefined);
  } catch (error) {
    backend.record_manifest(undefined, error instanceof Error ? error.message : String(error));
  }
  return timetableStatus();
}

/** One entry of the manifest. */
interface ManifestEntry {
  version: number;
  url: string;
  size_bytes: number;
  sha256: string;
}

/** Returns the SHA-256 digest of some bytes as lowercase hexadecimal. */
async function sha256Hex(bytes: Uint8Array<ArrayBuffer>): Promise<string> {
  const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", bytes));
  return Array.from(digest, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

/** Downloads the bundle at an address, reporting how many bytes have arrived. */
async function downloadBytes(
  url: URL,
  expectedBytes: number,
  onProgress: (receivedBytes: number) => void,
): Promise<Uint8Array<ArrayBuffer>> {
  const response = await fetch(url);
  if (!response.ok || response.body === null) {
    throw new Error(`the server answered ${response.status}`);
  }
  const bytes = new Uint8Array(expectedBytes);
  const reader = response.body.getReader();
  let received = 0;
  let lastReport = 0;
  for (;;) {
    const { done, value } = await reader.read();
    if (done) {
      break;
    }
    if (received + value.length > expectedBytes) {
      throw new Error("the file is bigger than the manifest says");
    }
    bytes.set(value, received);
    received += value.length;
    const now = Date.now();
    if (now - lastReport > 200) {
      lastReport = now;
      onProgress(received);
    }
  }
  if (received !== expectedBytes) {
    throw new Error("the file is smaller than the manifest says");
  }
  onProgress(received);
  return bytes;
}

/** Downloads the newest timetable that the app can read and starts planning with it. */
async function downloadTimetable(argumentsJson: string): Promise<string> {
  const progressText = (JSON.parse(argumentsJson) as { progress: string }).progress;
  const channelId = Number(progressText.slice(CHANNEL_PREFIX.length));
  const report = (stage: "Downloading" | "Unpacking", received: number, total: number) =>
    sendToChannel(
      channelId,
      JSON.stringify({ stage, received_bytes: received, total_bytes: total }),
    );
  if (manifestText === undefined) {
    await checkTimetable();
  }
  const status = JSON.parse(await timetableStatus()) as {
    available: { version: number; readable: boolean } | null;
  };
  if (manifestText === undefined || status.available === null) {
    throw timetableFailure("the server lists no timetable");
  }
  if (!status.available.readable) {
    throw timetableFailure("this version of the app cannot read the newest timetable");
  }
  const wanted = status.available.version;
  const entry = (JSON.parse(manifestText) as { bundles: ManifestEntry[] }).bundles.find(
    (candidate) => candidate.version === wanted,
  );
  if (entry === undefined) {
    throw timetableFailure("the manifest lost the timetable");
  }
  try {
    const compressed = await downloadBytes(
      new URL(entry.url, MANIFEST_URL),
      entry.size_bytes,
      (received) => report("Downloading", received, entry.size_bytes),
    );
    report("Unpacking", entry.size_bytes, entry.size_bytes);
    if ((await sha256Hex(compressed)) !== entry.sha256) {
      throw new Error("the download does not match its checksum");
    }
    const bundle = decompress(compressed);
    await activateBundle(bundle);
    await saveBundle({ version: entry.version, bytes: bundle });
  } catch (error) {
    throw timetableFailure(error instanceof Error ? error.message : String(error));
  }
  return timetableStatus();
}

/** The time the last Photon request was sent. */
let lastPhotonRequest = 0;

/** Waits for the turn of the next Photon request. Requests are spaced out one after another. */
let photonQueue: Promise<unknown> = Promise.resolve();

/** Fetches a Photon answer as text, no sooner than a second after the request before it. */
function photonFetch(url: string): Promise<string> {
  const turn = photonQueue.then(async () => {
    const wait = lastPhotonRequest + PHOTON_INTERVAL_MILLISECONDS - Date.now();
    if (wait > 0) {
      await new Promise((resolve) => setTimeout(resolve, wait));
    }
    lastPhotonRequest = Date.now();
    const response = await fetch(url);
    if (!response.ok) {
      throw new Error(`the server answered ${response.status}`);
    }
    return response.text();
  });
  photonQueue = turn.catch(() => undefined);
  return turn;
}

/** Photon answers of earlier name searches, by query. */
const photonAnswerCache = new Map<string, string>();

/**
 * Searches places by name with Photon. Returns only the places that the local search of the
 * backend does not find for the same query.
 */
async function searchPlacesOnline(argumentsJson: string): Promise<string> {
  const query = (JSON.parse(argumentsJson) as { query: string }).query;
  const normalizedQuery = query.trim().toLowerCase();
  if (normalizedQuery === "") {
    return "[]";
  }
  try {
    let answer = photonAnswerCache.get(normalizedQuery);
    if (answer === undefined) {
      const url = backend.photon_search_url(normalizedQuery, LANGUAGE);
      if (url === undefined) {
        return "[]";
      }
      answer = await photonFetch(url);
      photonAnswerCache.set(normalizedQuery, answer);
    }
    return backend.online_place_extras(query, answer);
  } catch (error) {
    throw JSON.stringify({
      PlaceSearch: { message: error instanceof Error ? error.message : String(error) },
    });
  }
}

/** The trip in the answer to an edit, which holds the places that still need a name. */
interface EditAnswer {
  trip?: { id: string };
}

/**
 * Names the places of a trip that have the name made from their coordinates. Looks up the town
 * of each in the background, and the backend renames the place if the traveller left it alone.
 */
function nameProvisionalPlaces(answerJson: string): void {
  const answer = JSON.parse(answerJson) as EditAnswer | null;
  if (answer?.trip === undefined) {
    return;
  }
  const tripId = answer.trip.id;
  const places = JSON.parse(backend.provisional_places(tripId)) as {
    placeId: unknown;
    coordinates: unknown;
    latitude: number;
    longitude: number;
  }[];
  for (const place of places) {
    const url = backend.photon_reverse_url(place.latitude, place.longitude, LANGUAGE);
    if (url === undefined) {
      continue;
    }
    void photonFetch(url)
      .then((body) => backend.photon_reverse_name(body))
      .then((name) => {
        if (name === undefined) {
          return undefined;
        }
        return backend.invoke(
          "web_name_place",
          JSON.stringify({ tripId, placeId: place.placeId, coordinates: place.coordinates, name }),
        );
      })
      .catch((error) => console.warn("could not name a place", error));
  }
}

/** Runs a command. */
async function run(request: CommandRequest): Promise<string> {
  switch (request.command) {
    case "search_places_online":
      return searchPlacesOnline(request.args);
    case "check_timetable":
      return checkTimetable();
    case "download_timetable":
      return downloadTimetable(request.args);
    case "apply_trip_edit":
    case "undo_trip_edit":
    case "redo_trip_edit":
    case "add_place_at_coordinates": {
      const answer = await backend.invoke(request.command, request.args);
      nameProvisionalPlaces(answer);
      return answer;
    }
    default:
      return backend.invoke(request.command, request.args);
  }
}

/** The message that the page sends when the user returns to it. */
interface PageShown {
  kind: "shown";
}

self.addEventListener("online", () => relays?.updateNow());

self.onmessage = async (event: MessageEvent<CommandRequest | PageShown>) => {
  const request = event.data;
  if ("kind" in request) {
    relays?.updateNow();
    return;
  }
  try {
    if (request.command === "list_trips") {
      reply({ kind: "result", id: request.id, json: await listTrips() });
      return;
    }
    await started;
    reply({ kind: "result", id: request.id, json: await run(request) });
    // The command can start the synchronization.
    relays?.update();
  } catch (error) {
    // The backend rejects with text, and so do the commands above. Anything else is a bug.
    const message = typeof error === "string" ? error : String(error);
    reply({ kind: "failure", id: request.id, message });
  }
};
