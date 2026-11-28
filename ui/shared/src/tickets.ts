// Helpers for showing ticket plans.

import type {
  EuroCents,
  LayoutLinkKind,
  EuroRange,
  LiveQuote,
  Price,
  PriceKind,
  PriceTotal,
  SimilarTrip,
  TicketItem,
  TicketRide,
  TicketStrategy,
} from "./bindings";

/** Formats an amount in euro cents, such as `€12.50`, and `€12` for whole euros. */
export function formatEuro(cents: EuroCents): string {
  const euro = cents / 100;
  return Number.isInteger(euro) ? `€${euro}` : `€${euro.toFixed(2)}`;
}

/** Formats a range, such as `€70 to €200`, or one amount when both ends are the same. */
export function formatPriceRange(low: EuroCents, high: EuroCents): string {
  return low === high ? formatEuro(low) : `${formatEuro(low)} to ${formatEuro(high)}`;
}

/** The largest ratio of the high end to the low end of an estimate that shows as one amount. */
export const NARROW_RANGE_RATIO = 1.06;

/** The width of an estimate that always shows as one amount, which rounding to 10 cents hides. */
export const NARROW_RANGE_MINIMUM_CENTS = 20;

/** The largest width of an estimate that shows as one amount, so `~€X` is never far from X. */
export const NARROW_RANGE_MAXIMUM_CENTS = 400;

/**
 * Returns the one amount that an estimate with a narrow range shows, or `null` when the range is
 * too wide or its low end is not positive. A range is narrow when its width is at most 6 percent
 * of its low end, bounded below by `NARROW_RANGE_MINIMUM_CENTS` and above by
 * `NARROW_RANGE_MAXIMUM_CENTS`. The amount is the whole euro inside the range that is nearest to
 * the median. When no whole euro lies inside the range, the amount is the median rounded to the
 * nearest 10 cents.
 */
export function roundEstimate(range: EuroRange): EuroCents | null {
  const largestWidth = Math.min(
    Math.max((NARROW_RANGE_RATIO - 1) * range.low, NARROW_RANGE_MINIMUM_CENTS),
    NARROW_RANGE_MAXIMUM_CENTS,
  );
  if (range.low <= 0 || range.high - range.low > largestWidth) {
    return null;
  }
  // Whole euros are the multiples of 100 cents, so the first and the last one inside the range
  // are the rounded-up low end and the rounded-down high end.
  const lowestWholeEuro = Math.ceil(range.low / 100) * 100;
  const highestWholeEuro = Math.floor(range.high / 100) * 100;
  if (lowestWholeEuro <= highestWholeEuro) {
    const nearestWholeEuro = Math.round(range.median / 100) * 100;
    // The median can round to a whole euro outside the range, so the result is clamped to the range.
    return Math.min(Math.max(nearestWholeEuro, lowestWholeEuro), highestWholeEuro);
  }
  return Math.round(range.median / 10) * 10;
}

/**
 * Formats a price of a ticket as a range. An estimate with a narrow range shows as one rounded
 * amount with a tilde, as `roundEstimate` gives it, so an estimate never reads as exact. A live
 * price and a published price are exact and stay plain.
 */
function formatKnownPrice(low: EuroCents, high: EuroCents, kind: PriceKind): string {
  if (kind === "Range") {
    const roundedAmount = roundEstimate({ low, median: Math.round((low + high) / 2), high });
    if (roundedAmount !== null) {
      return `~${formatEuro(roundedAmount)}`;
    }
    if (low === high) {
      return `~${formatEuro(low)}`;
    }
  }
  return formatPriceRange(low, high);
}

/**
 * Formats a planned journey's estimated price as its median with its range, such as
 * `about €48 (€39 to €61)`. An estimate with a narrow range shows as one rounded amount with a
 * tilde, such as `~€48`, as `roundEstimate` gives it. An estimate is never written as an exact
 * amount.
 */
export function formatEuroRange(range: EuroRange): string {
  const roundedAmount = roundEstimate(range);
  if (roundedAmount !== null) {
    return `~${formatEuro(roundedAmount)}`;
  }
  if (range.low === range.high) {
    return `~${formatEuro(range.median)}`;
  }
  return `about ${formatEuro(range.median)} (${formatEuro(range.low)} to ${formatEuro(range.high)})`;
}

/**
 * Formats a planned journey's estimated price for a small slot, as its range such as `€39 to €61`.
 * An estimate with a narrow range shows as one rounded amount with a tilde, such as `~€48`, as
 * `roundEstimate` gives it. The median belongs in a tooltip.
 */
export function formatEstimate(range: EuroRange): string {
  const roundedAmount = roundEstimate(range);
  if (roundedAmount !== null) {
    return `~${formatEuro(roundedAmount)}`;
  }
  if (range.low === range.high) {
    return `~${formatEuro(range.median)}`;
  }
  return formatPriceRange(range.low, range.high);
}

/**
 * Formats the price of a planned journey for a small slot. A live price with one amount shows as
 * that amount. A live price that still has a range, because a ticket of the journey has no live
 * price or the site gave a range, shows as the range. Every estimate shows as a range or with a
 * tilde. Returns `null` when the journey has no price.
 */
export function formatJourneyPrice(price: EuroRange | null | undefined, live: boolean): string | null {
  if (price === null || price === undefined) {
    return null;
  }
  return live && price.low === price.high ? formatEuro(price.median) : formatEstimate(price);
}

/** Says where the price of a planned journey comes from, for the tooltip of its slot. */
export function describeJourneyPrice(price: EuroRange, live: boolean): string {
  if (!live) {
    return `An estimate from the price model, about ${formatEuro(price.median)}.`;
  }
  return price.low === price.high
    ? "A live price from the booking site."
    : "Live prices from the booking sites where they exist, and estimates for the other tickets.";
}

/**
 * Formats a price as its range in euro, followed by the amount in the currency the source gave
 * it in when that is not the euro, such as `€52 (50 CHF)`.
 */
export function formatPrice(price: Price): string {
  const euro = formatKnownPrice(price.low, price.high, price.kind);
  const original = price.original ?? null;
  if (original === null) {
    return euro;
  }
  const units = original.hundredths / 100;
  const amount = Number.isInteger(units) ? String(units) : units.toFixed(2);
  return `${euro} (${amount} ${original.currency})`;
}

/**
 * Formats the total of a strategy as a range. A total that is an estimate with a narrow range
 * shows as one rounded amount with a tilde. The total is summed before it is rounded.
 */
export function formatTotal(total: PriceTotal): string {
  return formatKnownPrice(total.low, total.high, total.kind);
}

/** Says what a layout link leads to, for its tooltip and its accessible name. */
export function layoutLinkTitle(kind: LayoutLinkKind): string {
  switch (kind) {
    case "Train":
      return "Train layout on vagonWEB";
    case "ApproximateTrain":
      return "Layout of another operator's train with this number, on vagonWEB";
    case "CategoryList":
      return "Trains of this category on vagonWEB";
    case "OperatorList":
      return "Trains of this operator on vagonWEB";
  }
}

/** Names a kind of price for its badge. */
export function priceKindLabel(kind: PriceKind): string {
  switch (kind) {
    case "Formula":
      return "Published price";
    case "Live":
      return "Live quote";
    case "Range":
      return "Estimate";
  }
}

/** Says what a kind of price means, for its tooltip. */
export function priceKindDescription(kind: PriceKind): string {
  switch (kind) {
    case "Formula":
      return "A published price list or tariff. A cheaper fare may exist.";
    case "Live":
      return "A quote from the operator for this train and date.";
    case "Range":
      return "A rough estimate with a lowest and a highest price.";
  }
}

/** The colours that tickets of a strategy take in turn, as CSS colour values. */
const ticketColours = ["#1f6fb2", "#b25e1f", "#2f8f5b", "#8a3fa8", "#b2331f", "#6b7280"];

/** Returns the colour of the ticket with an id, which stays the same for the same id. */
export function ticketColour(ticketId: number): string {
  return ticketColours[ticketId % ticketColours.length]!;
}

/** Returns the local date of a ride's departure as `YYYY-MM-DD`. */
export function rideDate(ride: TicketRide): string {
  const parts = new Intl.DateTimeFormat("en-CA", {
    year: "numeric",
    month: "2-digit",
    day: "2-digit",
    timeZone: ride.time_zone,
  }).formatToParts(new Date(ride.departure_time * 60_000));
  const part = (type: string) => parts.find((entry) => entry.type === type)?.value ?? "";
  return `${part("year")}-${part("month")}-${part("day")}`;
}

/** Groups the indices of rides by the local date of their departure, in travel order. */
export function ridesByDate(rides: readonly TicketRide[]): { date: string; indices: number[] }[] {
  const groups: { date: string; indices: number[] }[] = [];
  rides.forEach((ride, index) => {
    const date = rideDate(ride);
    const last = groups[groups.length - 1];
    if (last !== undefined && last.date === date) {
      last.indices.push(index);
    } else {
      groups.push({ date, indices: [index] });
    }
  });
  return groups;
}

/** The answers of booking sites, by the key of the ticket they are for. `null` means none. */
export type LivePrices = ReadonlyMap<string, LiveQuote | null>;

/** Returns the key that a ticket's live price is kept under, or `null` for a ticket with none. */
export function liveQuoteKey(item: TicketItem): string | null {
  const request = item.live_quote_request;
  if (request === null) {
    return null;
  }
  const search = request.site_search ?? null;
  const searchKey = search === null ? "" : `${search.origin_code}~${search.destination_code}~${search.local_departure}`;
  const accommodation = request.accommodation ?? null;
  const accommodationKey = accommodation === null ? "" : `${accommodation.train}~${accommodation.with_pass}`;
  return `${request.booking_link}|${request.first_departure_time}|${request.ride_count}|${(request.train_labels ?? []).join(",")}|${request.travel_class}|${searchKey}|${accommodationKey}`;
}

/** Returns the live price of a ticket, or `null` when it has none yet. */
export function livePriceOf(item: TicketItem, live: LivePrices): Price | null {
  const key = liveQuoteKey(item);
  const quote = key === null ? null : (live.get(key) ?? null);
  return quote === null || typeof quote === "string" ? null : (quote.Priced?.price ?? null);
}

/**
 * Returns the estimate to compare with the live price of a ticket. The price of the ticket itself
 * is an estimate that can already include the live price.
 */
export function estimateOf(item: TicketItem, live: LivePrices): Price {
  const key = liveQuoteKey(item);
  const quote = key === null ? null : (live.get(key) ?? null);
  const priced = quote === null || typeof quote === "string" ? null : (quote.Priced ?? null);
  return priced?.estimate ?? item.price;
}

/** Returns the similar trip that the booking site sells in place of the planned one, or `null`. */
export function similarTripOf(item: TicketItem, live: LivePrices): SimilarTrip | null {
  const key = liveQuoteKey(item);
  const quote = key === null ? null : (live.get(key) ?? null);
  return quote === null || typeof quote === "string" ? null : (quote.Similar ?? null);
}

/** Returns whether the booking site shows the trip of a ticket and sells no ticket for it. */
export function isLiveUnavailable(item: TicketItem, live: LivePrices): boolean {
  const key = liveQuoteKey(item);
  return key !== null && live.get(key) === "Unavailable";
}

/** Returns whether the lookup of a ticket's live price is over and found nothing, as when the site failed. */
export function isLiveFailed(item: TicketItem, live: LivePrices): boolean {
  const key = liveQuoteKey(item);
  return key !== null && live.has(key) && live.get(key) === null;
}

/** Returns the price to show for a ticket: its live price if it has one, else its estimate. */
export function effectivePrice(item: TicketItem, live: LivePrices): Price {
  return livePriceOf(item, live) ?? item.price;
}

/** Adds up the prices of a strategy, with a live price in place of the estimate where there is one. */
export function adjustedTotal(strategy: TicketStrategy, live: LivePrices): PriceTotal {
  const order: PriceKind[] = ["Formula", "Live", "Range"];
  let low = 0;
  let high = 0;
  let kind: PriceKind = "Formula";
  for (const item of strategy.items) {
    const price = effectivePrice(item, live);
    low += price.low;
    high += price.high;
    if (order.indexOf(price.kind) > order.indexOf(kind)) {
      kind = price.kind;
    }
  }
  return { low, high, kind };
}

/** Returns whether the live price of a ticket is still being looked up. */
export function isLivePending(item: TicketItem, live: LivePrices, loading: boolean): boolean {
  const key = liveQuoteKey(item);
  return loading && key !== null && !live.has(key);
}

/** Returns whether any ticket of a strategy has a live price still being looked up. */
export function hasPendingLivePrice(
  strategy: TicketStrategy,
  live: LivePrices,
  loading: boolean,
): boolean {
  return strategy.items.some((item) => isLivePending(item, live, loading));
}
