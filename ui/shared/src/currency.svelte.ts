// The main currency of the traveller, which the app shows all prices in. Prices are stored and
// compared in euro, so the app converts them only when it shows them. The pick stays in the
// browser storage of this device.

/** The currencies the traveller can pick, by ISO code, in the order the picker lists them. */
export const CURRENCY_CODES = [
  "EUR",
  "GBP",
  "CHF",
  "USD",
  "CAD",
  "SEK",
  "NOK",
  "DKK",
  "PLN",
  "CZK",
  "HUF",
] as const;

/** A currency the app can show prices in. */
export type CurrencyCode = (typeof CURRENCY_CODES)[number];

/**
 * Euro for one unit of each currency, for when the latest rates are not known. The values are
 * the ones in the `[exchange_rates]` table of `data/fares/tariffs.toml`, which a test checks.
 */
export const BUNDLED_EURO_PER_UNIT: Readonly<Record<CurrencyCode, number>> = {
  EUR: 1,
  GBP: 1.1814,
  CHF: 1.0742,
  USD: 0.89469,
  CAD: 0.62771,
  SEK: 0.089095,
  NOK: 0.093353,
  DKK: 0.13379,
  PLN: 0.22818,
  CZK: 0.040938,
  HUF: 0.0027267,
};

/** The text before an amount, for the currencies that have a common symbol. */
const SYMBOLS: Partial<Record<CurrencyCode, string>> = {
  EUR: "€",
  GBP: "£",
  USD: "$",
  CAD: "CA$",
};

/** The key of the traveller's pick in the browser storage. */
const currencyStorageKey = "btt.currency";

/** Returns whether a text is the code of a currency the traveller can pick. */
export function isCurrencyCode(text: string): text is CurrencyCode {
  return (CURRENCY_CODES as readonly string[]).includes(text);
}

/** Returns the pick stored on this device, or the euro when there is none. */
function readStoredCurrency(): CurrencyCode {
  try {
    const stored = localStorage.getItem(currencyStorageKey);
    return stored !== null && isCurrencyCode(stored) ? stored : "EUR";
  } catch {
    return "EUR";
  }
}

/** The main currency and the rates that convert euro to it. */
export const currency = $state<{ code: CurrencyCode; euroPerUnit: Record<CurrencyCode, number> }>({
  code: readStoredCurrency(),
  euroPerUnit: { ...BUNDLED_EURO_PER_UNIT },
});

/** Sets the main currency and stores the pick. */
export function setMainCurrency(code: CurrencyCode): void {
  currency.code = code;
  try {
    localStorage.setItem(currencyStorageKey, code);
  } catch {
    // Without storage the pick lasts until the app closes.
  }
}

/** Replaces bundled rates with newer ones. Unknown currencies and unusable rates are ignored. */
export function updateExchangeRates(euroPerUnit: Partial<Record<string, number | null>>): void {
  for (const [code, rate] of Object.entries(euroPerUnit)) {
    if (isCurrencyCode(code) && typeof rate === "number" && rate > 0) {
      currency.euroPerUnit[code] = rate;
    }
  }
}

/** Converts euro cents to hundredths of the main currency. The result is not rounded. */
export function convertFromEuro(cents: number): number {
  return cents / currency.euroPerUnit[currency.code];
}

/**
 * Formats an amount in hundredths of the main currency, such as `€12.50`, and `€12` for whole
 * units. A forint amount has no decimals, because one forint is less than one euro cent.
 */
export function formatMainAmount(hundredths: number): string {
  const units = currency.code === "HUF" ? Math.round(hundredths / 100) : Math.round(hundredths) / 100;
  const amount = Number.isInteger(units) ? String(units) : units.toFixed(2);
  const symbol = SYMBOLS[currency.code];
  // A code is separated from the amount by a non-breaking space.
  return symbol === undefined ? `${currency.code}\u00a0${amount}` : `${symbol}${amount}`;
}
