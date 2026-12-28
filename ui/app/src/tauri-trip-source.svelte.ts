// Editable trip source backed by Tauri commands and a planning event channel.

import { appFeatures } from "@btt/shared/app-features";
import { commands } from "@btt/shared/bindings";
import type {
  CommandError,
  EuroRange,
  GeoCoordinates,
  LegPlan,
  NearbyDaySuggestion,
  PassScenarioLeg,
  PlaceSearchResult,
  PlanningRunId,
  PlanningSessionEvent,
  Trip,
  TripEdit,
  TripEditNotice,
  TripEditOutcome,
  TripHistoryState,
  TripId,
  TicketLeg,
  TripPlaceId,
} from "@btt/shared/bindings";
import { itineraryRows, plannedArrivalDate, tripPlaces } from "@btt/shared/itinerary";
import { journeyKey, liveCandidates } from "@btt/shared/live-ranking";
import {
  scenarioLeg,
  selectedScenario,
  type PassScenarioState,
} from "@btt/shared/scenarios";
import type { LegViewState, TripViewState } from "@btt/shared/trip-source";
import { Channel } from "@tauri-apps/api/core";
import { SvelteMap, SvelteSet } from "svelte/reactivity";

/** Turns a command error into a message for the user. */
export function commandErrorMessage(error: CommandError): string {
  if (error === "TripTooLargeForLink") {
    return "This trip is too big for a link.";
  }
  if (error === "ReadOnlyTrip") {
    return "You can only view this trip. Save a private copy to change it.";
  }
  if (error === "InvalidInvitation") {
    return "This is not a link or code of BigTrainTrip.";
  }
  if (error === "OwnPairingCode") {
    return "This is the code of this device. Enter the code of the other device.";
  }
  if (error === "UnpairedDevice") {
    return "You unpaired the other device. Connect it to the internet, then use a new code.";
  }
  if (error.TripNotFound !== undefined) {
    return "This trip no longer exists.";
  }
  if (error.TripNotOpen !== undefined) {
    return "This trip is not open. Reopen it from the trip list.";
  }
  if (error.InvalidEdit !== undefined) {
    return "That change does not fit the itinerary.";
  }
  if (error.Storage !== undefined) {
    return `Saving failed: ${error.Storage.message}`;
  }
  if (error.Sharing !== undefined) {
    return `Sharing failed: ${error.Sharing.message}`;
  }
  if (error.BackupUnreadable !== undefined) {
    return `This backup cannot be restored: ${error.BackupUnreadable.message}.`;
  }
  if (error.TripFileUnreadable !== undefined) {
    return `This trip file cannot be opened: ${error.TripFileUnreadable.message}.`;
  }
  if (error.StartDateOutsideTimetable !== undefined) {
    const { first, last } = error.StartDateOutsideTimetable;
    return `The timetable only covers ${first} to ${last}.`;
  }
  if (error.Timetable !== undefined) {
    return `Timetable failed: ${error.Timetable.message}`;
  }
  if (error.DataLocation !== undefined) {
    return `Changing the data location failed: ${error.DataLocation.message}`;
  }
  if (error.Synchronization !== undefined) {
    return `The connection to other devices failed: ${error.Synchronization.message}`;
  }
  return `Place search failed: ${error.PlaceSearch.message}`;
}

/** An open trip that the desktop app edits and plans through the Rust backend. */
export class TauriTripSource implements TripViewState {
  readonly kind = "editable";
  trip: Trip = $state()!;
  readonly legStatesByArrivalPlace = new SvelteMap<TripPlaceId, LegViewState>();
  readonly nearbyDaysByArrivalPlace = new SvelteMap<TripPlaceId, NearbyDaySuggestion>();
  readonly extrasPendingArrivalPlaces = new SvelteSet<TripPlaceId>();
  notices: TripEditNotice[] = $state([]);
  errorMessage: string | null = $state(null);
  /** What undo and redo would do. A newly opened trip has no history. */
  history: TripHistoryState = $state({ undo_description: null, redo_description: null });
  passScenarios: PassScenarioState | null = $state(null);
  readonly livePricesByJourney = new SvelteMap<string, EuroRange>();
  /** Latest planning run. Events of older runs are stale and get dropped. */
  private latestRunId: PlanningRunId = -1;
  /** Counts requests for pass scenarios, so an answer to an older one gets dropped. */
  private scenarioRequestNumber = 0;
  /** Journeys waiting for a live price lookup, in the order the legs were planned. */
  private liveQueue: { key: string; leg: TicketLeg }[] = [];
  /** Keys of the journeys whose live price was looked up or is queued, so none repeats. */
  private readonly liveKeysSeen = new Set<string>();
  /** Whether a loop works through `liveQueue`. */
  private liveLookupRunning = false;
  /** Set when the trip closes, which stops the live lookups. */
  private closed = false;

  private constructor(trip: Trip) {
    this.trip = trip;
  }

  get viewState(): TripViewState {
    return this;
  }

  /** Opens a trip and starts receiving its planning events. */
  static async open(tripId: TripId): Promise<TauriTripSource | CommandError> {
    const events = new Channel<PlanningSessionEvent>();
    let source: TauriTripSource | null = null;
    // Events can arrive before `openTrip` returns, so they wait until the source exists.
    const earlyEvents: PlanningSessionEvent[] = [];
    events.onmessage = (event) => {
      if (source === null) {
        earlyEvents.push(event);
      } else {
        source.handleEvent(event);
      }
    };
    const result = await commands.openTrip(tripId, events);
    if (result.status === "error") {
      return result.error;
    }
    source = new TauriTripSource(result.data);
    for (const event of earlyEvents) {
      source.handleEvent(event);
    }
    return source;
  }

  /** Stops planning. The source must not be used afterwards. */
  async close(): Promise<void> {
    this.closed = true;
    await commands.closeTrip(this.trip.id);
  }

  async applyEdit(edit: TripEdit): Promise<void> {
    this.acceptEditResult(await commands.applyTripEdit(this.trip.id, edit));
  }

  async addPlaceAt(coordinates: GeoCoordinates): Promise<void> {
    this.acceptEditResult(await commands.addPlaceAtCoordinates(this.trip.id, coordinates));
  }

  async undo(): Promise<void> {
    this.acceptHistoryStep(await commands.undoTripEdit(this.trip.id));
  }

  async redo(): Promise<void> {
    this.acceptHistoryStep(await commands.redoTripEdit(this.trip.id));
  }

  /** Takes the trip from an undo or redo, which returns nothing when its stack is empty. */
  private acceptHistoryStep(
    result:
      | { status: "ok"; data: TripEditOutcome | null }
      | { status: "error"; error: CommandError },
  ): void {
    if (result.status === "ok" && result.data === null) {
      return;
    }
    this.acceptEditResult(
      result.status === "ok" ? { status: "ok", data: result.data! } : result,
    );
  }

  /** Takes the trip and notices from an edit command, or shows its error. */
  private acceptEditResult(
    result: { status: "ok"; data: TripEditOutcome } | { status: "error"; error: CommandError },
  ): void {
    if (result.status === "error") {
      this.errorMessage = commandErrorMessage(result.error);
      return;
    }
    this.errorMessage = null;
    this.trip = result.data.trip;
    this.notices = result.data.notices;
    this.history = result.data.history;
    this.forgetRemovedLegs();
  }

  selectScenario(index: number): void {
    if (this.passScenarios !== null) {
      this.passScenarios = { ...this.passScenarios, selectedIndex: index };
    }
  }

  async searchPlaces(query: string): Promise<PlaceSearchResult[]> {
    const result = await commands.searchPlaces(query);
    if (result.status === "error") {
      this.errorMessage = commandErrorMessage(result.error);
      return [];
    }
    return result.data;
  }

  async searchPlacesOnline(query: string): Promise<PlaceSearchResult[]> {
    const result = await commands.searchPlacesOnline(query);
    if (result.status === "error") {
      // Without a network connection the local results are all there is, so the failure is
      // not shown.
      console.warn("the online place search failed", commandErrorMessage(result.error));
      return [];
    }
    return result.data;
  }

  /** Applies one planning event to the leg states. */
  private handleEvent(event: PlanningSessionEvent): void {
    if (event.TripChanged !== undefined) {
      this.trip = event.TripChanged;
      this.forgetRemovedLegs();
    } else if (event.TripReplaced !== undefined) {
      this.trip = event.TripReplaced;
      this.notices = [];
      // The backend forgets the history, because an undo would revert the edit of someone else.
      this.history = { undo_description: null, redo_description: null };
      this.forgetRemovedLegs();
    } else if (event.PlanningStarted !== undefined) {
      if (event.PlanningStarted.run_id < this.latestRunId) {
        return;
      }
      this.latestRunId = event.PlanningStarted.run_id;
      for (const placeId of event.PlanningStarted.replanned_arrival_place_ids) {
        this.legStatesByArrivalPlace.set(placeId, { status: "pending" });
        this.nearbyDaysByArrivalPlace.delete(placeId);
        this.extrasPendingArrivalPlaces.delete(placeId);
      }
      // A replanned leg changes what the pass scenarios are built from.
      if (event.PlanningStarted.replanned_arrival_place_ids.length > 0) {
        this.passScenarios = null;
      }
    } else if (event.LegPlanned !== undefined) {
      const { run_id, arrival_place_id, result, extras_pending } = event.LegPlanned;
      if (run_id !== this.latestRunId) {
        return;
      }
      this.legStatesByArrivalPlace.set(
        arrival_place_id,
        result.Found !== undefined
          ? { status: "found", legPlan: result.Found }
          : { status: "none", reason: result.NoJourneyFound },
      );
      if (result.Found !== undefined && extras_pending === true) {
        this.extrasPendingArrivalPlaces.add(arrival_place_id);
      } else {
        this.extrasPendingArrivalPlaces.delete(arrival_place_id);
      }
      if (result.Found !== undefined) {
        this.queueLiveLookups(arrival_place_id, result.Found);
      }
    } else if (event.LegExtrasPlanned !== undefined) {
      const { run_id, arrival_place_id, extras } = event.LegExtrasPlanned;
      if (run_id !== this.latestRunId) {
        return;
      }
      const state = this.legStatesByArrivalPlace.get(arrival_place_id);
      if (state?.status === "found") {
        this.legStatesByArrivalPlace.set(arrival_place_id, {
          status: "found",
          legPlan: {
            ...state.legPlan,
            chosen_journey: extras.chosen_journey,
            alternative_journeys: extras.alternative_journeys,
            station_table: extras.station_table,
            best_journey_cost: extras.best_journey_cost,
            pass_options: extras.pass_options,
          },
        });
      }
      this.extrasPendingArrivalPlaces.delete(arrival_place_id);
      // The pass options changed, so the scenarios built from the old ones are stale.
      this.passScenarios = null;
      this.refreshPassScenariosWhenExtrasAreDone();
    } else if (event.NearbyDaySuggested !== undefined) {
      const { run_id, arrival_place_id, suggestion } = event.NearbyDaySuggested;
      if (run_id !== this.latestRunId) {
        return;
      }
      this.nearbyDaysByArrivalPlace.set(arrival_place_id, suggestion);
    } else if (event.PlanningFinished !== undefined) {
      if (event.PlanningFinished.run_id === this.latestRunId) {
        this.refreshPassScenariosWhenExtrasAreDone();
      }
    }
  }

  /**
   * Builds the pass scenarios once no leg waits for its extras, because the pass options are
   * among them. The last extras to arrive call this again.
   */
  private refreshPassScenariosWhenExtrasAreDone(): void {
    if (this.extrasPendingArrivalPlaces.size === 0) {
      void this.refreshPassScenarios();
    }
  }

  /**
   * Queues live price lookups for the candidates of a leg, when the traveller weighs prices and
   * allows live prices. The lookups run one after the other in the background, because each
   * takes seconds and the booking sites space their requests.
   */
  private queueLiveLookups(arrivalPlaceId: TripPlaceId, legPlan: LegPlan): void {
    const preferences = this.trip.preferences;
    if (
      !appFeatures().livePrices ||
      preferences.price_weight === 0 ||
      !preferences.ticket_preferences.live_prices
    ) {
      return;
    }
    for (const journey of liveCandidates(legPlan)) {
      const key = journeyKey(journey);
      if (this.liveKeysSeen.has(key)) {
        continue;
      }
      this.liveKeysSeen.add(key);
      this.liveQueue.push({
        key,
        leg: { arrival_place_id: arrivalPlaceId, journey, stations: legPlan.station_table },
      });
    }
    if (!this.liveLookupRunning) {
      void this.runLiveLookups();
    }
  }

  /**
   * Queues a live price lookup for the chosen journey of every planned leg that has none yet, at
   * any price weight. The Tickets screen calls this once it has the live prices of its tickets.
   * The backend keeps its answers, so a ticket that the Tickets screen already looked up with the
   * same request costs no new lookup.
   */
  lookUpChosenLivePrices(): void {
    if (!appFeatures().livePrices || !this.trip.preferences.ticket_preferences.live_prices) {
      return;
    }
    for (const [arrivalPlaceId, state] of this.legStatesByArrivalPlace) {
      if (state.status !== "found") {
        continue;
      }
      const journey = state.legPlan.chosen_journey;
      const key = journeyKey(journey);
      // A lookup that found nothing before may find the quotes of the Tickets screen now.
      if (this.livePricesByJourney.has(key) || this.liveQueue.some((queued) => queued.key === key)) {
        continue;
      }
      this.liveKeysSeen.add(key);
      this.liveQueue.push({
        key,
        leg: { arrival_place_id: arrivalPlaceId, journey, stations: state.legPlan.station_table },
      });
    }
    if (!this.liveLookupRunning) {
      void this.runLiveLookups();
    }
  }

  /** Looks up the queued journeys until the queue is empty or the trip closes. */
  private async runLiveLookups(): Promise<void> {
    this.liveLookupRunning = true;
    try {
      for (let next = this.liveQueue.shift(); next !== undefined && !this.closed; next = this.liveQueue.shift()) {
        const result = await commands.liveJourneyPrice(this.trip.id, next.leg);
        if (result.status === "ok" && result.data !== null) {
          this.livePricesByJourney.set(next.key, result.data);
        }
      }
    } finally {
      this.liveLookupRunning = false;
    }
  }

  /**
   * Asks the backend for the pass scenarios of the planned legs. Without a price weight a pass
   * saves nothing that counts, and without pass options there is nothing to choose, so the
   * trip then has none. The pick survives when a scenario with the same pass comes back.
   */
  private async refreshPassScenarios(): Promise<void> {
    this.scenarioRequestNumber += 1;
    const requestNumber = this.scenarioRequestNumber;
    const plannedArrivalDates = new Map<TripPlaceId, string>();
    for (const [placeId, state] of this.legStatesByArrivalPlace) {
      if (state.status === "found") {
        plannedArrivalDates.set(placeId, plannedArrivalDate(state.legPlan));
      }
    }
    const legs: PassScenarioLeg[] = [];
    const arrivalPlaceIds: TripPlaceId[] = [];
    for (const leg of itineraryRows(this.trip, plannedArrivalDates).legs) {
      const state = this.legStatesByArrivalPlace.get(leg.arrivalPlace.id);
      if (state?.status === "found") {
        legs.push(scenarioLeg(state.legPlan, leg.departureDate));
        arrivalPlaceIds.push(leg.arrivalPlace.id);
      }
    }
    if (this.trip.preferences.price_weight === 0 || !legs.some((leg) => leg.pass_options.length > 0)) {
      this.passScenarios = null;
      return;
    }
    const result = await commands.planPassScenarios(this.trip.id, legs);
    if (requestNumber !== this.scenarioRequestNumber) {
      return;
    }
    if (result.status === "error") {
      this.errorMessage = commandErrorMessage(result.error);
      return;
    }
    // Without an earlier pick the lowest total, which comes first, is the default.
    const picked = selectedScenario(this.passScenarios);
    const kept =
      picked === null
        ? 0
        : result.data.findIndex((scenario) => (scenario.pass?.name ?? null) === (picked.pass?.name ?? null));
    this.passScenarios = {
      scenarios: result.data,
      arrivalPlaceIds,
      selectedIndex: Math.max(kept, 0),
    };
  }

  /** Drops leg states of places the trip no longer has. */
  private forgetRemovedLegs(): void {
    const placeIds = new Set(tripPlaces(this.trip.itinerary).map((place) => place.id));
    for (const placeId of this.legStatesByArrivalPlace.keys()) {
      if (!placeIds.has(placeId)) {
        this.legStatesByArrivalPlace.delete(placeId);
        this.nearbyDaysByArrivalPlace.delete(placeId);
        this.extrasPendingArrivalPlaces.delete(placeId);
      }
    }
  }
}
