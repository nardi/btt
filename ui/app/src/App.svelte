<script lang="ts">
  // The desktop app: a list of trips, or the itinerary of the open trip.
  import {
    commands,
    type GeoCoordinates,
    type Traveller,
    type TravellerId,
    type LiveQuote,
    type OperatorEndDate,
    type SynchronizationStatus,
    type TicketItem,
    type TicketLeg,
    type TicketPlan,
    type TimetableStatus,
    type TripId,
    type TripSummary,
  } from "@btt/shared/bindings";
  import { slideDirection, slideScreen } from "@btt/shared/motion";
  import ItineraryView from "@btt/shared/components/ItineraryView.svelte";
  import SetupView from "@btt/shared/components/SetupView.svelte";
  import TicketsView from "@btt/shared/components/TicketsView.svelte";
  import TripMap from "@btt/shared/components/TripMap.svelte";
  import CurrencySelect from "@btt/shared/components/CurrencySelect.svelte";
  import ThemeSwitch from "@btt/shared/components/ThemeSwitch.svelte";
  import Icon from "@btt/shared/components/Icon.svelte";
  import { itineraryRows, journeyRides, legLine, type LegLine } from "@btt/shared/itinerary";
  import { operatorGaps, tripLastDate } from "@btt/shared/timetable-coverage";
  import { arrivalPlaceOfTicket, journeyOfSimilarTrip } from "@btt/shared/similar-trip";
  import { liveQuoteKey, similarTripOf } from "@btt/shared/tickets";
  import { legViewState, plannedArrivalDates, type TripSource } from "@btt/shared/trip-source";
  import { appFeatures } from "@btt/shared/app-features";
  import { CURRENCY_CODES, updateExchangeRates } from "@btt/shared/currency.svelte";
  import { suggestedDeviceName } from "@btt/shared/device-name";
  import type { PlaceFocusRequest } from "@btt/shared/map-features";
  import { Channel } from "@tauri-apps/api/core";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { onMount } from "svelte";

  import { commandErrorMessage, TauriTripSource } from "./tauri-trip-source.svelte";
  import {
    describeLastEdit,
    describeSynchronizationProblem,
    findTripSynchronization,
    takeInvitationLink,
  } from "./synchronization";
  import AboutDialog from "./AboutDialog.svelte";
  import HomeScreenNotice from "./HomeScreenNotice.svelte";
  import PairingConfirmation from "./PairingConfirmation.svelte";
  import PairingDialog from "./PairingDialog.svelte";
  import ProblemReportDialog from "./ProblemReportDialog.svelte";
  import ShareDialog from "./ShareDialog.svelte";
  import PortableModeDialog from "./PortableModeDialog.svelte";
  import TimetableCoverageWarning from "./TimetableCoverageWarning.svelte";
  import TimetableDialog from "./TimetableDialog.svelte";
  import SettingsDialog from "./SettingsDialog.svelte";
  import TripList from "./TripList.svelte";

  /** The features of this build, which are fewer in the web app. */
  const features = appFeatures();

  /** The trip list, or `null` until the backend returned it. */
  let trips: TripSummary[] | null = $state(null);
  /** The trip that the app is opening, or `null`. */
  let openingTripId: TripId | null = $state(null);
  let openSource: TauriTripSource | null = $state(null);
  let errorMessage: string | null = $state(null);
  let selectedPlaceId: number | null = $state(null);
  let focusRequest: PlaceFocusRequest | null = $state(null);
  let showProblemReport = $state(false);
  let showShare = $state(false);
  /** What the app knows about its timetable, or `null` until the backend answered. */
  let timetableStatus: TimetableStatus | null = $state(null);
  let showTimetable = $state(false);
  /** Whether the About dialog is open, above the trip list or the open trip. */
  let showAbout = $state(false);
  let showSettings = $state(false);

  /** The connection to other devices, or `null` when the app does not have this feature. */
  let synchronizationStatus: SynchronizationStatus | null = $state(null);
  let showPairing = $state(false);
  /** The pairing link that waits for the confirmation of the user. */
  let pairingLink: string | null = $state(null);
  /** The trips that the list had when the user opened a trip link, until the new trip arrives. */
  let tripsBeforeInvitation: ReadonlySet<TripId> | null = $state(null);
  /** The name of this device in the dialogs for pairing. */
  let deviceName = $state(suggestedDeviceName());
  /** The connection of the open trip to other devices, or `null` for a trip without one. */
  const openTripConnection = $derived.by(() => {
    const source = openSource;
    return source === null ? null : findTripSynchronization(synchronizationStatus, source.trip.id);
  });
  /** The warning for an open trip that can differ on other devices, or `null`. */
  const openTripProblem = $derived.by(() => {
    const source = openSource;
    return source === null
      ? null
      : describeSynchronizationProblem(synchronizationStatus, source.trip.id);
  });
  const isReadOnly = $derived(
    openTripConnection !== null && openTripConnection.editability !== "Editable",
  );
  /** The open trip as the views use it, without edit functions when the user can only view it. */
  const viewSource: TripSource | null = $derived(
    openSource !== null && isReadOnly ? { kind: "readonly", viewState: openSource } : openSource,
  );

  /** Whether the first-launch question about the data location is open. */
  let showPortableQuestion = $state(false);
  /** The operators whose trains stop before the end of the timetable the planner uses. */
  let operatorEnds: OperatorEndDate[] = $state([]);
  /** The day the open trip reaches its destination, by the plan where there is one. */
  const tripEnd = $derived.by(() => {
    const source = openSource;
    return source === null ? null : tripLastDate(source.trip, plannedArrivalDates(source));
  });
  /** The operators with no trains on the last day of the open trip. */
  const gaps = $derived(tripEnd === null ? [] : operatorGaps(operatorEnds, tripEnd));
  /** The screens of an open trip. A trip opens on planning. */
  type Screen = "setup" | "planning" | "tickets";
  let screen: Screen = $state("planning");
  const screens: { screen: Screen; label: string; enabled: boolean }[] = [
    { screen: "setup", label: "Setup", enabled: true },
    { screen: "planning", label: "Planning", enabled: true },
    { screen: "tickets", label: "Tickets", enabled: true },
  ];
  /** The side that the next screen slides in from: 1 for the right, -1 for the left. */
  let screenDirection: 1 | -1 = $state(1);
  /**
   * Whether the traveller switched between the list and the map since the screen opened. Only
   * then do the list and the map slide, so a screen that opens does not slide twice.
   */
  let viewSwitched = $state(false);
  /** Opens a screen. The screen slides in from the right when it is after the current one. */
  function showScreen(next: Screen) {
    screenDirection = slideDirection(
      screens.map((entry) => entry.screen),
      screen,
      next,
    );
    viewSwitched = false;
    screen = next;
  }
  /** Shows the list or the map on a phone in portrait, and slides to it. */
  function showMap(showsMap: boolean) {
    viewSwitched = true;
    phoneShowsMap = showsMap;
  }
  let travellers: Traveller[] = $state([]);
  /** The tickets of the open trip, as the backend last priced them. */
  let ticketPlan: TicketPlan | null = $state(null);
  let ticketsLoading = $state(false);
  /** Legs of the open trip that have no journey, which the ticket plan leaves out. */
  let unplannedLegs = $state(0);
  /** Live prices from booking sites by ticket, with `null` for a ticket the site gave none for. */
  let livePrices: Map<string, LiveQuote | null> = $state(new Map());
  let liveLoading = $state(false);
  /** The keys of the tickets whose live price is being looked up again. */
  let retrying: ReadonlySet<string> = $state(new Set());
  /** The color of each leg of the open trip by its arrival place, as the itinerary draws it. */
  const legLines: ReadonlyMap<number, LegLine> = $derived.by(() => {
    const source = openSource;
    if (source === null) {
      return new Map();
    }
    return new Map(
      itineraryRows(source.trip).legs.map(
        (leg, index) => [leg.arrivalPlace.id, legLine(leg.travelMode, index + 1)] as const,
      ),
    );
  });
  /** Numbers the pricing requests, so that a late answer to an old request is dropped. */
  let ticketRequestNumber = 0;
  /** Where the map of the open trip looks, for problem reports. */
  let mapView: { center: GeoCoordinates; zoom: number } | null = $state(null);

  /** Counts the requests for the trip list, so that a late answer to an older one is dropped. */
  let tripsRequestNumber = 0;

  async function refreshTrips() {
    tripsRequestNumber += 1;
    const requestNumber = tripsRequestNumber;
    const sourceBefore = openSource;
    const result = await commands.listTrips();
    if (requestNumber !== tripsRequestNumber) {
      return;
    }
    if (result.status === "error") {
      errorMessage = commandErrorMessage(result.error);
      return;
    }
    trips = result.data;
    if (
      sourceBefore !== null &&
      sourceBefore === openSource &&
      !result.data.some((trip) => trip.trip_id === sourceBefore.trip.id)
    ) {
      await closeTrip();
      errorMessage = "The open trip was deleted.";
    }
    await openArrivedTrip();
  }

  /** Opens the trip of a link when the trip has arrived and the timetable is installed. */
  async function openArrivedTrip() {
    if (timetableStatus === null || timetableStatus.installed === null) {
      return;
    }
    const known = tripsBeforeInvitation;
    const arrived = known === null ? undefined : trips?.find((trip) => !known.has(trip.trip_id));
    if (arrived !== undefined && openSource === null) {
      tripsBeforeInvitation = null;
      await openTrip(arrived.trip_id);
    }
  }

  /** Receives the status of the synchronization, which also reports each changed trip. */
  function watchSynchronization() {
    const events = new Channel<SynchronizationStatus>();
    events.onmessage = (status) => {
      synchronizationStatus = status;
      void refreshTrips();
      void refreshTravellers();
    };
    void commands.watchSynchronization(events);
  }

  /** Opens a code or link of another device. Returns the message of a failure, or `null`. */
  async function openInvitation(link: string): Promise<string | null> {
    const kind = await commands.readInvitation(link);
    if (kind.status === "error") {
      return commandErrorMessage(kind.error);
    }
    if (kind.data === "Pairing") {
      showPairing = false;
      pairingLink = link;
      restoreDeviceName();
      return null;
    }
    // The request is newer than the list that the app shows, which can be empty after the start.
    const known = await commands.listTrips();
    if (openSource !== null) {
      await closeTrip();
    }
    tripsBeforeInvitation = new Set(
      known.status === "ok" ? known.data.map((trip) => trip.trip_id) : [],
    );
    if (synchronizationStatus?.editor_name === "" && suggestedName !== "") {
      await commands.setEditorName(suggestedName);
    }
    const message = await acceptInvitation(link);
    showPairing = message !== null && showPairing;
    if (message !== null) {
      tripsBeforeInvitation = null;
    }
    return message;
  }

  /** Shows the saved name of this device. Without a saved name, the entered name stays. */
  function restoreDeviceName() {
    deviceName = synchronizationStatus?.device_name || deviceName;
  }

  function openPairing() {
    restoreDeviceName();
    showPairing = true;
  }

  /** Accepts an invitation. Returns the message of a failure, or `null`. */
  async function acceptInvitation(link: string): Promise<string | null> {
    const result = await commands.acceptInvitation(link, deviceName.trim() || suggestedDeviceName());
    return result.status === "error" ? commandErrorMessage(result.error) : null;
  }

  /** Pairs with the device of the link that the user confirmed. */
  async function confirmPairing() {
    const link = pairingLink;
    pairingLink = null;
    if (link !== null) {
      errorMessage = await acceptInvitation(link);
    }
  }

  /** Opens the invitation in the address of the page. */
  async function openInvitationInAddress() {
    const link = takeInvitationLink();
    if (link !== null) {
      errorMessage = await openInvitation(link);
    }
  }

  /** Saves a private copy of the open trip and opens it. */
  async function copyOpenTrip() {
    if (openSource === null) {
      return;
    }
    const result = await commands.copyTrip(openSource.trip.id);
    if (result.status === "ok") {
      await closeTrip();
      await openTrip(result.data.id);
    } else {
      errorMessage = commandErrorMessage(result.error);
    }
  }

  /** Counts the changes of travellers here, so that a list from before a change is dropped. */
  let travellerChangeNumber = 0;

  /** The name that the app proposes for the user, which is the name of the first traveller. */
  const suggestedName = $derived(travellers[0]?.name ?? "");

  async function refreshTravellers() {
    const changeNumber = travellerChangeNumber;
    const result = await commands.listTravellers();
    if (changeNumber !== travellerChangeNumber) {
      return;
    }
    if (result.status === "ok") {
      travellers = result.data;
    } else {
      errorMessage = commandErrorMessage(result.error);
    }
  }

  /** Saves a traveller profile and shows it in the list at once. */
  async function saveTraveller(traveller: Traveller) {
    travellerChangeNumber += 1;
    const known = travellers.some((existing) => existing.id === traveller.id);
    travellers = known
      ? travellers.map((existing) => (existing.id === traveller.id ? traveller : existing))
      : [...travellers, traveller];
    const result = await commands.saveTraveller(traveller);
    if (result.status === "error") {
      errorMessage = commandErrorMessage(result.error);
      await refreshTravellers();
    }
  }

  async function deleteTraveller(travellerId: TravellerId) {
    const result = await commands.deleteTraveller(travellerId);
    if (result.status === "error") {
      errorMessage = commandErrorMessage(result.error);
    }
    await refreshTravellers();
  }

  async function openTrip(tripId: TripId) {
    // The web app can take some seconds to open a trip right after its start.
    if (openingTripId !== null) {
      return;
    }
    openingTripId = tripId;
    try {
      const opened = await TauriTripSource.open(tripId);
      if (opened instanceof TauriTripSource) {
        openSource = opened;
        screen = "planning";
        errorMessage = null;
      } else {
        errorMessage = commandErrorMessage(opened);
      }
    } finally {
      openingTripId = null;
    }
  }

  async function createTrip(name: string, startDate: string) {
    const result = await commands.createTrip(name, startDate);
    if (result.status === "ok") {
      await openTrip(result.data.id);
    } else {
      errorMessage = commandErrorMessage(result.error);
    }
  }

  /** Stores the trip of a `.btt` file as a new trip and opens it. */
  async function importTrip(contents: string) {
    const result = await commands.importTripFile(contents);
    if (result.status === "ok") {
      await refreshTrips();
      await openTrip(result.data.id);
    } else {
      errorMessage = commandErrorMessage(result.error);
    }
  }

  async function deleteTrip(tripId: TripId) {
    const result = await commands.deleteTrip(tripId);
    if (result.status === "error") {
      errorMessage = commandErrorMessage(result.error);
    }
    await refreshTrips();
  }

  async function closeTrip() {
    await openSource?.close();
    openSource = null;
    showShare = false;
    showProblemReport = false;
    selectedPlaceId = null;
    focusRequest = null;
    await refreshTrips();
  }

  async function renameTrip(name: string) {
    const trimmed = name.trim();
    if (openSource !== null && trimmed !== "" && trimmed !== openSource.trip.name) {
      await openSource.applyEdit({ RenameTrip: trimmed });
    }
  }

  /**
   * Whether a phone in portrait shows the map of the planning screen instead of the itinerary.
   * Wider screens show both, and ignore it.
   */
  let phoneShowsMap = $state(false);

  /** Selects a place and asks the map to move to it. A phone in portrait then shows the map. */
  function focusPlace(placeId: number) {
    phoneShowsMap = true;
    selectedPlaceId = placeId;
    focusRequest = { placeId, requestNumber: (focusRequest?.requestNumber ?? 0) + 1 };
  }

  /**
   * Undoes on Ctrl+Z and redoes on Ctrl+Shift+Z or Ctrl+Y. A text field keeps its own undo for
   * typing, so the shortcuts only act when the focus is elsewhere.
   */
  function handleHistoryShortcut(event: KeyboardEvent) {
    if (openSource === null || isReadOnly || !(event.ctrlKey || event.metaKey) || event.altKey) {
      return;
    }
    const target = event.target;
    const isTextField =
      target instanceof HTMLInputElement ||
      target instanceof HTMLTextAreaElement ||
      target instanceof HTMLSelectElement ||
      (target instanceof HTMLElement && target.isContentEditable);
    if (isTextField) {
      return;
    }
    const key = event.key.toLowerCase();
    if (key === "z" && !event.shiftKey) {
      event.preventDefault();
      void openSource.undo();
    } else if ((key === "z" && event.shiftKey) || key === "y") {
      event.preventDefault();
      void openSource.redo();
    }
  }

  /** Prices the trip whenever the tickets screen is open and the journeys or travellers change. */
  $effect(() => {
    const source = openSource;
    if (screen !== "tickets" || source === null) {
      return;
    }
    // The plan depends on the saved travellers, so a change to them prices the trip again.
    void travellers;
    const legs: TicketLeg[] = [];
    let missing = 0;
    for (const leg of itineraryRows(source.trip).legs) {
      // A leg on a pass day of the picked scenario is priced with its pass journey.
      const state = legViewState(source, leg.arrivalPlace.id);
      if (state?.status === "found") {
        legs.push({
          arrival_place_id: leg.arrivalPlace.id,
          journey: state.legPlan.chosen_journey,
          stations: state.legPlan.station_table,
        });
      } else {
        missing += 1;
      }
    }
    unplannedLegs = missing;
    ticketsLoading = true;
    ticketRequestNumber += 1;
    const requestNumber = ticketRequestNumber;
    void commands.planTickets(source.trip.id, legs).then((result) => {
      if (requestNumber !== ticketRequestNumber) {
        return;
      }
      ticketsLoading = false;
      if (result.status === "ok") {
        ticketPlan = result.data;
        void fetchLivePrices(result.data, requestNumber);
      } else {
        errorMessage = commandErrorMessage(result.error);
      }
    });
  });

  /**
   * Looks up the live price of each ticket that has a booking site to ask, one after the other.
   * The backend keeps the answers and spaces its requests, so a repeat costs nothing.
   */
  async function fetchLivePrices(plan: TicketPlan, requestNumber: number) {
    if (!features.livePrices) {
      return;
    }
    const requests = new Map<string, NonNullable<(typeof plan.strategies)[number]["items"][number]["live_quote_request"]>>();
    for (const strategy of plan.strategies) {
      for (const item of strategy.items) {
        const key = liveQuoteKey(item);
        if (key !== null && item.live_quote_request !== null && !livePrices.has(key)) {
          requests.set(key, item.live_quote_request);
        }
      }
    }
    if (requests.size === 0) {
      openSource?.lookUpChosenLivePrices();
      return;
    }
    liveLoading = true;
    for (const [key, request] of requests) {
      if (requestNumber !== ticketRequestNumber) {
        break;
      }
      const result = await commands.fetchLiveQuote(request);
      const next = new Map(livePrices);
      next.set(key, result.status === "ok" ? result.data : null);
      livePrices = next;
    }
    if (requestNumber === ticketRequestNumber) {
      liveLoading = false;
      // The planning screen marks a price as live once the journey has one, and most of the
      // quotes it needs are now at hand.
      openSource?.lookUpChosenLivePrices();
    }
  }

  /**
   * Looks up the live price of one ticket again. The backend keeps a site's answer for half an
   * hour, so the request asks it to ask the site anew.
   */
  async function retryLivePrice(item: TicketItem) {
    const key = liveQuoteKey(item);
    const request = item.live_quote_request;
    if (key === null || request === null || retrying.has(key)) {
      return;
    }
    retrying = new Set(retrying).add(key);
    const requestNumber = ticketRequestNumber;
    const result = await commands.fetchLiveQuote({ ...request, refresh: true });
    if (requestNumber === ticketRequestNumber) {
      const next = new Map(livePrices);
      next.set(key, result.status === "ok" ? result.data : null);
      livePrices = next;
    }
    const remaining = new Set(retrying);
    remaining.delete(key);
    retrying = remaining;
  }

  /**
   * Returns the journey of the leg that is the similar trip a booking site sells for a ticket,
   * and the place the leg arrives at, or `null` when the planner has no such journey.
   */
  function similarJourneyOf(item: TicketItem) {
    const similar = similarTripOf(item, livePrices);
    const place = ticketPlan === null ? null : arrivalPlaceOfTicket(ticketPlan, item);
    const state = place === null ? undefined : openSource?.legStatesByArrivalPlace.get(place);
    if (similar === null || place === null || state === undefined || state.status !== "found") {
      return null;
    }
    const journey = journeyOfSimilarTrip(state.legPlan, similar);
    return journey === null ? null : { place, journey };
  }

  /** Plans the leg of a ticket with the similar trip that its booking site sells. */
  async function switchToSimilarTrip(item: TicketItem) {
    const found = similarJourneyOf(item);
    if (found === null) {
      return;
    }
    const choice = {
      first_departure_time: found.journey.first_ride.departure_time,
      trains: journeyRides(found.journey).map((ride) => ride.train_label),
    };
    await openSource?.applyEdit({ ChooseJourney: { arrival_place_id: found.place, choice } });
  }

  /** Opens a booking link in the system browser. */
  async function openBookingLink(url: string) {
    try {
      await openUrl(url);
    } catch {
      errorMessage = "The link could not be opened.";
    }
  }

  /** Keeps the new status, and reads the operator end dates again when the timetable changed. */
  async function updateTimetableStatus(status: TimetableStatus) {
    const changed = status.installed?.version !== timetableStatus?.installed?.version;
    timetableStatus = status;
    if (changed) {
      operatorEnds = await commands.operatorEndDates();
    }
    await openArrivedTrip();
  }

  /**
   * Reads the timetable status and opens the dialog when the app has no timetable. Then checks
   * the server if the traveller allows it, and opens the dialog for a newer timetable.
   */
  async function startTimetableUpdates() {
    timetableStatus = await commands.timetableStatus();
    await openArrivedTrip();
    operatorEnds = await commands.operatorEndDates();
    // Without a timetable the app cannot plan, so it looks for one even when checks are off.
    if (!timetableStatus.checks_enabled && timetableStatus.installed !== null) {
      return;
    }
    const checked = await commands.checkTimetable();
    if (checked.status === "ok") {
      timetableStatus = checked.data;
      const { installed, available } = checked.data;
      if (available?.newer && available.readable && installed !== null) {
        showTimetable = true;
      }
    }
  }

  /** Opens the first-launch question when the portable build has not asked it yet. */
  async function checkPortableQuestion() {
    if (!features.dataLocation) {
      return;
    }
    const location = await commands.dataLocationStatus();
    if (location.status === "ok" && location.data.question_pending) {
      showPortableQuestion = true;
    }
  }

  /** Replaces the bundled exchange rates with the latest ones. The bundled ones stay on failure. */
  async function refreshExchangeRates() {
    const result = await commands.exchangeRates([...CURRENCY_CODES]);
    if (result.status === "ok") {
      updateExchangeRates(result.data);
    }
  }

  onMount(() => {
    void refreshTrips();
    void refreshTravellers();
    void startTimetableUpdates();
    void checkPortableQuestion();
    // The web app keeps the bundled rates, because the ECB file cannot be read from a web page.
    if (!features.runsInBrowser) {
      void refreshExchangeRates();
    }
    if (features.synchronization) {
      watchSynchronization();
      void openInvitationInAddress();
    }
  });
</script>

<svelte:document
  onvisibilitychange={() => {
    // The user can close a hidden app, so its uploads must not wait for more edits.
    if (features.synchronization && document.visibilityState === "hidden") {
      void commands.flushUploads();
    }
  }}
/>

<svelte:window
  onkeydown={handleHistoryShortcut}
  onhashchange={() => {
    if (features.synchronization) {
      void openInvitationInAddress();
    }
  }}
/>

<main class:trip-open={openSource !== null}>
  {#if showPortableQuestion}
    <PortableModeDialog onAnswered={() => (showPortableQuestion = false)} />
  {/if}

  {#if timetableStatus !== null && (showTimetable || timetableStatus.installed === null)}
    <TimetableDialog
      status={timetableStatus}
      onStatus={updateTimetableStatus}
      onClose={() => (showTimetable = false)}
    />
  {/if}

  {#if errorMessage !== null}
    <p class="error" role="alert">{errorMessage}</p>
  {/if}

  <!-- The settings close before another screen opens, so that the screen is not behind them. -->
  {#if showSettings}
    <SettingsDialog
      pairedDeviceCount={synchronizationStatus?.paired_devices.length ?? null}
      onImport={(contents) => {
        showSettings = false;
        void importTrip(contents);
      }}
      onPair={() => {
        showSettings = false;
        openPairing();
      }}
      onAbout={() => {
        showSettings = false;
        showAbout = true;
      }}
      onRestored={async () => {
        await refreshTrips();
        await refreshTravellers();
      }}
      onClose={() => (showSettings = false)}
    />
  {/if}

  {#if showAbout}
    <AboutDialog onClose={() => (showAbout = false)} />
  {/if}

  {#if showPairing && synchronizationStatus !== null}
    <PairingDialog
      status={synchronizationStatus}
      bind:deviceName
      onEnterCode={openInvitation}
      onClose={() => (showPairing = false)}
    />
  {/if}
  {#if pairingLink !== null}
    <PairingConfirmation
      bind:deviceName
      onPair={() => void confirmPairing()}
      onClose={() => (pairingLink = null)}
    />
  {/if}

  {#if openSource === null || viewSource === null}
    {#if synchronizationStatus !== null}
      <HomeScreenNotice
        status={synchronizationStatus}
        hasTrips={trips !== null && trips.length > 0}
        deviceName={synchronizationStatus.device_name || deviceName}
        onEnterCode={openPairing}
      />
      {#if tripsBeforeInvitation !== null}
        <p class="notice" role="status">
          Waiting for the shared trip. If the trip is already in the list, you can open it there.
          <button type="button" onclick={() => (tripsBeforeInvitation = null)}>Hide</button>
        </p>
      {/if}
      {#if synchronizationStatus.trips_that_need_newer_app > 0}
        <p class="notice" role="status">Update the app to see all your trips.</p>
      {/if}
      {#if synchronizationStatus.is_clock_wrong}
        <p class="notice" role="status">
          Your changes are not synchronized. Check the date and time of this device.
        </p>
      {/if}
    {/if}
    {#if timetableStatus !== null && !showTimetable && timetableStatus.installed?.running_out}
      <p class="notice">
        {#if timetableStatus.installed !== null && timetableStatus.installed.days_left < 0}
          The timetable has expired.
        {:else}
          The timetable ends in {timetableStatus.installed?.days_left} days.
        {/if}
        <button type="button" onclick={() => (showTimetable = true)}>Timetable</button>
      </p>
    {/if}
    <TripList
      {trips}
      {openingTripId}
      {synchronizationStatus}
      firstDate={timetableStatus?.installed?.valid_from ?? null}
      lastDate={timetableStatus?.installed?.valid_until ?? null}
      onCreate={createTrip} onOpen={openTrip} onDelete={deleteTrip} onSettings={() => (showSettings = true)} />
  {:else}
    <header class="trip-header">
      <button type="button" class="with-icon back-button" aria-label="Trips" onclick={closeTrip}>
        <Icon name="back" />
        <span class="wide-only">Trips</span>
      </button>
      <input
        class="trip-name"
        type="text"
        value={openSource.trip.name}
        aria-label="Trip name"
        readonly={isReadOnly}
        onchange={(event) => renameTrip(event.currentTarget.value)}
      />
      <label class="start-date">
        <span class="label">Start</span>
        <input
          type="date"
          class="numbers"
          aria-label="Start date"
          disabled={isReadOnly}
          value={openSource.trip.start_date}
          min={timetableStatus?.installed?.valid_from}
          max={timetableStatus?.installed?.valid_until}
          onchange={async (event) => {
            const input = event.currentTarget;
            if (input.value !== "") {
              await openSource?.applyEdit({ SetStartDate: input.value });
            }
            // A date the timetable does not cover is refused, and the field shows the old one.
            if (openSource !== null) {
              input.value = openSource.trip.start_date;
            }
          }}
        />
      </label>
      {#if gaps.length > 0 && tripEnd !== null}
        <TimetableCoverageWarning {gaps} lastDate={tripEnd} />
      {/if}
      <div class="history-buttons">
        <button
          type="button"
          class="icon-button large"
          disabled={isReadOnly || openSource.history.undo_description === null}
          aria-label="Undo"
          title={openSource.history.undo_description === null
            ? "Nothing to undo"
            : `Undo: ${openSource.history.undo_description} (Ctrl+Z)`}
          onclick={() => void openSource?.undo()}
        >
          <Icon name="undo" />
        </button>
        <button
          type="button"
          class="icon-button large"
          disabled={isReadOnly || openSource.history.redo_description === null}
          aria-label="Redo"
          title={openSource.history.redo_description === null
            ? "Nothing to redo"
            : `Redo: ${openSource.history.redo_description} (Ctrl+Shift+Z)`}
          onclick={() => void openSource?.redo()}
        >
          <Icon name="redo" />
        </button>
      </div>
      <CurrencySelect />
      <ThemeSwitch />
      <button type="button" class="share-button" onclick={() => (showShare = true)}>Share</button>
      <button
        type="button"
        class="report-button"
        aria-label="Report a problem"
        onclick={() => (showProblemReport = true)}
      >
        <span class="narrow-only"><Icon name="flag" size={18} /></span>
        <span class="wide-only">Report a problem</span>
      </button>
      <button
        type="button"
        class="about-button"
        aria-label="About"
        onclick={() => (showAbout = true)}
      >
        <span class="narrow-only"><Icon name="info" size={18} /></span>
        <span class="wide-only">About</span>
      </button>
      <!-- On a phone the header has two rows, and this element starts the second one. -->
      <span class="header-break" aria-hidden="true"></span>
    </header>
    {#if isReadOnly}
      <p class="notice">
        {#if openTripConnection?.editability === "NeedsNewerApp"}
          A newer version of the app saved this trip. Update the app to edit it.
        {:else}
          You can only view this trip.
          <button type="button" onclick={copyOpenTrip}>Save a private copy</button>
        {/if}
      </p>
    {/if}
    {#if openTripConnection !== null}
      <p class="notice last-edit">{describeLastEdit(openTripConnection)}</p>
    {/if}
    {#if openTripProblem !== null}
      <p class="notice synchronization-problem" role="status">
        <Icon name="warning" size={18} />
        {openTripProblem}
      </p>
    {/if}
    {#if openTripConnection?.has_other_copies}
      <p class="notice" role="status">
        Two people edited this trip at the same time. The trip list shows both versions.
      </p>
    {/if}
    {#if showShare}
      <ShareDialog
        tripId={openSource.trip.id}
        viewState={openSource.viewState}
        {synchronizationStatus}
        {suggestedName}
        onClose={() => (showShare = false)}
      />
    {/if}
    {#if showProblemReport}
      <ProblemReportDialog
        tripId={openSource.trip.id}
        {selectedPlaceId}
        {mapView}
        onClose={() => (showProblemReport = false)}
      />
    {/if}
    <nav
      class="tabs sign-track"
      aria-label="Screens"
      style:--sign-count={screens.length}
      style:--sign-index={screens.findIndex((entry) => entry.screen === screen)}
    >
      <span class="sign-plate" aria-hidden="true"></span>
      {#each screens as { screen: tab, label, enabled } (tab)}
        <button
          type="button"
          class:active={screen === tab}
          aria-current={screen === tab ? "page" : undefined}
          disabled={!enabled}
          onclick={() => showScreen(tab)}
        >
          {label}
        </button>
      {/each}
    </nav>
    <div class="panels">
    {#key screen}
      <div
        class="panel"
        in:slideScreen={{ direction: screenDirection }}
        out:slideScreen={{ direction: screenDirection }}
      >
        {#if screen === "setup"}
          <SetupView
            source={viewSource}
            {travellers}
            onSaveTraveller={saveTraveller}
            onDeleteTraveller={deleteTraveller}
          />
        {:else if screen === "tickets"}
          <TicketsView
            plan={ticketPlan}
            {legLines}
            loading={ticketsLoading}
            {livePrices}
            {liveLoading}
            {retrying}
            {unplannedLegs}
            onOpenLink={openBookingLink}
            onRetryLivePrice={retryLivePrice}
            canSwitchToSimilar={(item) => !isReadOnly && similarJourneyOf(item) !== null}
            onSwitchToSimilar={switchToSimilarTrip}
          />
        {:else}
          <!-- A phone in portrait shows the list or the map, and this control switches. -->
          <div
            class="view-switch sign-track"
            role="radiogroup"
            aria-label="View"
            style:--sign-index={phoneShowsMap ? 1 : 0}
          >
            <span class="sign-plate" aria-hidden="true"></span>
            <button
              type="button"
              role="radio"
              aria-checked={!phoneShowsMap}
              onclick={() => showMap(false)}
            >
              <Icon name="list" size={16} />
              List
            </button>
            <button
              type="button"
              role="radio"
              aria-checked={phoneShowsMap}
              onclick={() => showMap(true)}
            >
              <Icon name="map" size={16} />
              Map
            </button>
          </div>
          <div class="workspace" class:shows-map={phoneShowsMap} class:switched={viewSwitched}>
            <div class="itinerary-column">
              <ItineraryView
                source={viewSource}
                {selectedPlaceId}
                onSelect={(placeId) => (selectedPlaceId = placeId)}
                onFocus={focusPlace}
                onOpenSetup={() => showScreen("setup")}
              />
            </div>
            <div class="map-column">
              <TripMap
                source={viewSource}
                {selectedPlaceId}
                {focusRequest}
                onSelect={(placeId) => (selectedPlaceId = placeId)}
                onViewChange={(view) => (mapView = view)}
              />
            </div>
          </div>
        {/if}
      </div>
    {/key}
    </div>
  {/if}
</main>

<style>
  main {
    max-width: 880px;
    margin: 0 auto;
    padding: var(--space-6) var(--space-4);
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
    box-sizing: border-box;
  }

  main.trip-open {
    max-width: none;
    height: 100vh;
    padding: var(--space-4);
  }

  .trip-header {
    display: flex;
    align-items: center;
    gap: var(--space-6);
  }

  .trip-name {
    flex: 1;
    min-width: 0;
    padding: 0;
    border: none;
    border-radius: 0;
    background: none;
    font-size: var(--text-title);
    font-weight: 700;
  }

  .trip-name:focus-visible {
    outline-offset: 4px;
  }

  .start-date {
    display: flex;
    align-items: center;
    gap: var(--space-2);
  }

  .start-date .label {
    color: var(--color-text-muted);
  }

  .history-buttons {
    display: flex;
    gap: var(--space-1);
  }

  /* The tab bar is a sign with one plate that slides under the open screen. */
  .tabs {
    --sign-count: 3;
    flex: none;
  }

  .tabs button {
    position: relative;
    z-index: 1;
    border: none;
    border-radius: calc(var(--radius-sign) - 2px);
    background: none;
    padding: var(--space-2) var(--space-3);
    color: var(--color-text-muted);
    font-weight: 500;
    transition: color 200ms ease;
  }

  .tabs button:hover {
    background: none;
    color: var(--color-text);
  }

  .tabs button.active {
    color: var(--color-text);
    font-weight: 600;
  }

  /* A screen that enters and the screen that leaves share one grid cell, so they slide next to
     each other. The cell clips the sides but not the top and the bottom, so the focus rings and
     the add buttons of the cards stay visible. */
  .panels {
    display: grid;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
    flex: 1;
    min-height: 0;
    overflow-x: clip;
  }

  .panel {
    display: flex;
    flex-direction: column;
    grid-area: 1 / 1;
    min-height: 0;
  }

  .panel > * {
    flex: 1;
    min-height: 0;
  }

  .workspace {
    display: grid;
    grid-template-columns: minmax(420px, 1fr) minmax(300px, 1.2fr);
    gap: var(--space-4);
    flex: 1;
    min-height: 0;
  }

  .itinerary-column {
    overflow-y: auto;
    padding-right: var(--space-2);
  }

  .map-column {
    border: 1px solid var(--color-border);
    border-radius: var(--radius);
    overflow: hidden;
  }

  .error {
    margin: 0;
    color: var(--color-danger);
  }

  /* These elements only show on a phone, see the rules for narrow screens below. */
  .narrow-only,
  .header-break,
  .view-switch {
    display: none;
  }

  /* A window that is too narrow for the full header, such as a small laptop or a phone. The
     header drops the words of some buttons and the label of the start date. */
  @media (max-width: 1199px) {
    .trip-header {
      gap: var(--space-3);
    }

    /* The back, report and About buttons only hold an icon here, so they are round. The back
       button has the height of the Share button next to it. The report and About buttons have
       the size of the icon buttons in their row, which have the class `icon-button large`. */
    .back-button,
    .report-button,
    .about-button {
      flex: none;
      align-self: center;
      width: 36px;
      height: 36px;
      padding: 0;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      border-radius: 50%;
    }

    .report-button,
    .about-button {
      width: 32px;
      height: 32px;
    }

    .start-date .label,
    .wide-only {
      display: none;
    }

    .narrow-only {
      display: contents;
    }
  }

  /* A phone, or a tablet in portrait. The header has two rows. The trip name and the share
     button go on the first row, and the other controls on the second one. */
  @media (max-width: 719px), (pointer: coarse) and (max-width: 1023px) {
    .trip-header {
      flex-wrap: wrap;
      row-gap: var(--space-2);
    }

    /* The child components, such as the theme switch, follow the same order. */
    .trip-header > :global(*) {
      order: 3;
    }

    .back-button {
      order: 0;
    }

    .trip-name {
      order: 1;
    }

    .share-button {
      order: 2;
    }

    .header-break {
      display: block;
      order: 2;
      flex-basis: 100%;
      height: 0;
    }

    .about-button {
      margin-left: auto;
    }
  }

  /* A phone, in portrait or in landscape. The desktop window is never this narrow. */
  @media (max-width: 719px) {
    main {
      padding: var(--space-4) var(--space-3);
    }

    main.trip-open {
      height: 100dvh;
      padding: var(--space-3);
      gap: var(--space-3);
    }

    .trip-header {
      gap: var(--space-2);
    }

    /* The second row has no room for the report button, so it follows the Share button. */
    .report-button {
      order: 2;
    }

    .trip-name {
      font-size: var(--text-lead);
    }

    .workspace {
      grid-template-columns: minmax(0, 1fr);
    }

    .itinerary-column {
      padding-right: 0;
    }

    .workspace:not(.shows-map) .map-column,
    .workspace.shows-map .itinerary-column {
      display: none;
    }

    /* The list and the map slide in from the side of their place in the switch. The sides of the
       workspace are clipped, so the page does not scroll sideways during the slide. */
    .workspace {
      overflow-x: clip;
    }

    .workspace.switched.shows-map .map-column {
      animation: slide-in-from-right 480ms var(--ease-slide);
    }

    .workspace.switched:not(.shows-map) .itinerary-column {
      animation: slide-in-from-left 480ms var(--ease-slide);
    }

    /* The switch is a sign with two halves under the tabs. A plate slides under the half that
       is chosen. */
    .panel > .view-switch {
      display: grid;
      flex: none;
      margin-bottom: var(--space-3);
    }

    .view-switch button {
      position: relative;
      z-index: 1;
      display: inline-flex;
      align-items: center;
      justify-content: center;
      gap: var(--space-1);
      padding: var(--space-1) var(--space-3);
      border: none;
      border-radius: calc(var(--radius-sign) - 2px);
      background: none;
      color: var(--color-text-muted);
      font-weight: 500;
    }

    .view-switch button:hover {
      background: none;
      color: var(--color-text);
    }

    .view-switch button[aria-checked="true"] {
      color: var(--color-text);
      font-weight: 600;
    }
  }

  /* A phone in landscape: the header takes one row, and the list and the map stand side by
     side. */
  @media (max-width: 719px) and (max-height: 500px) {
    main.trip-open {
      padding: var(--space-2) var(--space-3);
      gap: var(--space-2);
    }

    .trip-header {
      flex-wrap: nowrap;
    }

    .header-break,
    .panel > .view-switch {
      display: none;
    }

    .tabs button {
      padding-block: var(--space-1);
    }

    .workspace {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
      gap: var(--space-2);
    }

    .workspace:not(.shows-map) .map-column,
    .workspace.shows-map .itinerary-column {
      display: block;
    }
  }

  @keyframes slide-in-from-right {
    from {
      transform: translateX(100%);
    }
  }

  @keyframes slide-in-from-left {
    from {
      transform: translateX(-100%);
    }
  }

  .notice {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    margin: 0;
    color: var(--color-text-muted);
  }

  .synchronization-problem :global(svg) {
    flex: none;
    color: var(--color-notice);
  }

  .last-edit {
    font-size: var(--text-small);
  }
</style>
