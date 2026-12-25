// What the interface shows about the connection of a trip to other devices and people.

import type {
  SynchronizationStatus,
  TripAuthor,
  TripId,
  TripSynchronization,
} from "@btt/shared/bindings";

/** The start of the part of an address that contains an invitation. */
const INVITATION_FRAGMENT = "#join=";

/** The format of the time of an edit. */
const EDIT_TIME_FORMAT = new Intl.DateTimeFormat("en-GB", {
  day: "numeric",
  month: "short",
  hour: "2-digit",
  minute: "2-digit",
});

/** The format of the time that tells two versions of a trip apart. */
const VERSION_TIME_FORMAT = new Intl.DateTimeFormat("en-GB", {
  day: "numeric",
  month: "short",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
});

/** Returns the connection of a trip, or `null` when only this device has the trip. */
export function findTripSynchronization(
  status: SynchronizationStatus | null,
  tripId: TripId,
): TripSynchronization | null {
  return status?.trips.find((trip) => trip.trip_id === tripId) ?? null;
}

/** Returns who created or edited a trip, as the end of a sentence. */
function describeAuthor(author: TripAuthor): string {
  if (author === "ThisDevice") {
    return "you";
  }
  if (author.PairedDevice !== undefined) {
    return `you (${author.PairedDevice.name || "another device"})`;
  }
  return author.OtherPerson.name || "someone";
}

/** Returns who saved the last version of a trip, and when. */
export function describeLastEdit(trip: TripSynchronization): string {
  // Two versions of a trip can have the same editor, and then only the time differs.
  const format = trip.has_other_copies ? VERSION_TIME_FORMAT : EDIT_TIME_FORMAT;
  const time = format.format(trip.edited_at * 1000);
  return `Last edited by ${describeAuthor(trip.last_editor)}, ${time}`;
}

/** Returns who created a trip and who edited it last. */
export function describeAuthors(trip: TripSynchronization): string {
  return `Created by ${describeAuthor(trip.creator)} · ${describeLastEdit(trip)}`;
}

/**
 * Returns a warning for a trip that can differ on other devices, or `null` when there is no such
 * reason.
 */
export function describeSynchronizationProblem(
  status: SynchronizationStatus | null,
  tripId: TripId,
): string | null {
  if (status === null) {
    return null;
  }
  const connection = findTripSynchronization(status, tripId);
  if (connection === null) {
    // A device that synchronizes everything connects each trip that it can send.
    return status.synchronizes_everything
      ? "This trip is not synchronized with your other devices."
      : null;
  }
  if (connection.delivery === "OnTime") {
    return null;
  }
  return status.is_clock_wrong
    ? "This trip is not synchronized. Check the date and time of this device."
    : "This trip may not be up to date on all devices. Check your internet connection.";
}

/** Returns what the user can do with a connected trip, or `null` for one that is not shared. */
export function describeSharing(trip: TripSynchronization): string | null {
  if (trip.editability === "NeedsNewerApp") {
    return "Update the app to edit";
  }
  if (trip.editability === "ViewOnly") {
    return "View only";
  }
  return trip.sharing === "Private" ? null : "Shared";
}

/**
 * Returns the invitation link in the address of the page and removes it from the address, or
 * returns `null`. A reload then does not open the invitation again.
 */
export function takeInvitationLink(): string | null {
  const { hash, href, pathname, search } = window.location;
  if (!hash.startsWith(INVITATION_FRAGMENT)) {
    return null;
  }
  window.history.replaceState(null, "", pathname + search);
  return href;
}
