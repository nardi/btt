<script lang="ts">
  // Lists stored trips and creates new ones.
  import { confirmPress } from "@btt/shared/confirm-press";
  import { stackIn, stackOut, staggerDelay } from "@btt/shared/motion";
  import type { SynchronizationStatus, TripId, TripSummary } from "@btt/shared/bindings";
  import { formatDate } from "@btt/shared/format";
  import Icon from "@btt/shared/components/Icon.svelte";
  import TripRouteMap from "@btt/shared/components/TripRouteMap.svelte";
  import Logo from "@btt/shared/components/Logo.svelte";

  import {
    describeAuthors,
    describeSharing,
    describeSynchronizationProblem,
    findTripSynchronization,
  } from "./synchronization";

  let {
    trips,
    openingTripId,
    synchronizationStatus,
    firstDate,
    lastDate,
    onCreate,
    onOpen,
    onDelete,
    onSettings,
  }: {
    /** The stored trips, or `null` while they load. */
    trips: TripSummary[] | null;
    /** The trip that the app is opening, or `null`. */
    openingTripId: TripId | null;
    /** The connection to other devices, or `null` when the app does not have this feature. */
    synchronizationStatus: SynchronizationStatus | null;
    /** The first day the timetable covers as `YYYY-MM-DD`, or `null` when the app has none. */
    firstDate: string | null;
    /** The last day the timetable covers as `YYYY-MM-DD`, or `null` when the app has none. */
    lastDate: string | null;
    onCreate: (name: string, startDate: string) => void;
    onOpen: (tripId: TripId) => void;
    onDelete: (tripId: TripId) => void;
    /** Opens the settings screen. */
    onSettings: () => void;
  } = $props();

  /** Returns the date two weeks from today, a typical planning horizon. */
  function dateInTwoWeeks(): string {
    const date = new Date();
    date.setDate(date.getDate() + 14);
    return `${date.getFullYear()}-${String(date.getMonth() + 1).padStart(2, "0")}-${String(date.getDate()).padStart(2, "0")}`;
  }

  /** Moves a date into the days the timetable covers. ISO dates compare in date order. */
  function clampToTimetable(date: string): string {
    if (lastDate !== null && date > lastDate) {
      return lastDate;
    }
    if (firstDate !== null && date < firstDate) {
      return firstDate;
    }
    return date;
  }

  /** Returns whether other people keep a trip when the user removes it. */
  function isShared(tripId: TripId): boolean {
    const connection = findTripSynchronization(synchronizationStatus, tripId);
    return connection !== null && connection.sharing !== "Private";
  }

  let newTripName = $state("");
  let newTripStartDate = $state(dateInTwoWeeks());
  // The timetable can arrive after this list shows, so the date follows the days it covers.
  $effect(() => {
    newTripStartDate = clampToTimetable(newTripStartDate);
  });

  function create(event: SubmitEvent) {
    event.preventDefault();
    const name = newTripName.trim();
    if (name !== "" && newTripStartDate !== "") {
      onCreate(name, newTripStartDate);
      newTripName = "";
    }
  }
</script>

<section class="trip-list">
  <div class="title-row">
    <Logo height={48} />
    <button type="button" class="with-icon" onclick={onSettings}>
      <Icon name="settings" />
      Settings
    </button>
  </div>
  <form class="new-trip" onsubmit={create}>
    <input type="text" placeholder="Name of a new trip" bind:value={newTripName} required />
    <input
      type="date"
      bind:value={newTripStartDate}
      min={firstDate}
      max={lastDate}
      required
    />
    <button type="submit" class="primary with-icon">
      <Icon name="plus" />
      Create trip
    </button>
  </form>

  {#if trips === null}
    <p class="empty" role="status">Loading trips…</p>
  {:else if trips.length === 0}
    <p class="empty">No trips yet.</p>
  {:else}
    <ul>
      {#each trips as trip, position (trip.trip_id)}
        {@const connection = findTripSynchronization(synchronizationStatus, trip.trip_id)}
        {@const sharing = connection === null ? null : describeSharing(connection)}
        {@const shared = isShared(trip.trip_id)}
        {@const problem = describeSynchronizationProblem(synchronizationStatus, trip.trip_id)}
        <li class="ticket" in:stackIn|global={{ delay: staggerDelay(position) }} out:stackOut>
          <!-- The map and the name open the trip too, as the larger target. -->
          <button type="button" class="open-area" onclick={() => onOpen(trip.trip_id)}>
            <TripRouteMap route={trip.route} />
            <span class="text">
              <span class="name">
                {trip.name}
                {#if problem !== null}
                  <span class="problem" role="img" aria-label={problem} title={problem}>
                    <Icon name="warning" size={18} />
                  </span>
                {/if}
              </span>
              <span class="details numbers">
                from {formatDate(trip.start_date)} · {trip.place_count}
                {trip.place_count === 1 ? "place" : "places"}{sharing === null ? "" : ` · ${sharing}`}
              </span>
              {#if connection !== null}
                <span class="details">{describeAuthors(connection)}</span>
              {/if}
              {#if openingTripId === trip.trip_id}
                <span class="details" role="status">Opening…</span>
              {/if}
            </span>
          </button>
          <button type="button" class="open-button" onclick={() => onOpen(trip.trip_id)}>Open</button>
          <button
            type="button"
            class="icon-button danger-hover"
            aria-label={shared ? "Leave trip" : "Delete trip"}
            {@attach confirmPress(
              shared ? "Press again to leave. Other people keep the trip." : "Press again to delete",
            )}
            title={shared ? "Leave trip" : "Delete trip"}
            onclick={() => onDelete(trip.trip_id)}
          >
            <Icon name="trash" />
          </button>
        </li>
      {/each}
    </ul>
  {/if}
</section>

<style>
  .trip-list {
    display: flex;
    flex-direction: column;
    gap: var(--space-4);
  }

  .title-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
  }

  .new-trip {
    display: flex;
    gap: var(--space-2);
  }

  .new-trip input[type="text"] {
    flex: 1;
  }

  ul {
    display: flex;
    flex-direction: column;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    list-style: none;
  }

  li {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-3) var(--space-4);
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: var(--radius);
  }

  .open-area {
    display: flex;
    flex: 1;
    align-items: center;
    gap: var(--space-3);
    min-width: 0;
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .open-area:hover {
    background: none;
  }

  .open-area:hover .name {
    color: var(--color-accent);
  }

  .text {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: var(--space-1);
  }

  .name {
    font-weight: 700;
    font-size: var(--text-lead);
  }

  .name {
    overflow-wrap: anywhere;
  }

  .problem {
    display: inline-flex;
    color: var(--color-notice);
    vertical-align: middle;
  }

  .details,
  .empty {
    color: var(--color-text-muted);
    font-size: var(--text-small);
  }

  /* A phone. The row of a trip opens the trip, so the open button goes. */
  @media (max-width: 719px) {
    .new-trip {
      flex-wrap: wrap;
    }

    .new-trip input[type="text"] {
      flex-basis: 100%;
    }

    .new-trip input[type="date"] {
      flex: 1;
      min-width: 0;
    }

    li {
      padding: var(--space-2) var(--space-3);
    }

    .open-button {
      display: none;
    }
  }
</style>
