import { afterEach, describe, expect, it } from "vitest";

import tariffs from "../../../data/fares/tariffs.toml?raw";
import {
  BUNDLED_EURO_PER_UNIT,
  currency,
  CURRENCY_CODES,
  setMainCurrency,
  updateExchangeRates,
} from "./currency.svelte";
import { formatAmount, formatDifference, formatEstimate, formatPrice } from "./tickets";

afterEach(() => {
  setMainCurrency("EUR");
  currency.euroPerUnit = { ...BUNDLED_EURO_PER_UNIT };
});

describe("BUNDLED_EURO_PER_UNIT", () => {
  it("has the rates of the fare data", () => {
    for (const code of CURRENCY_CODES.filter((code) => code !== "EUR")) {
      const rate = tariffs.match(new RegExp(`^${code.toLowerCase()}_to_eur = ([0-9.]+)$`, "m"))?.[1];
      expect(Number(rate), code).toBe(BUNDLED_EURO_PER_UNIT[code]);
    }
  });
});

describe("formatAmount", () => {
  it("converts to the main currency", () => {
    setMainCurrency("CHF");
    expect(formatAmount(10742)).toBe("CHF\u00a0100");
    setMainCurrency("USD");
    expect(formatAmount(1000)).toBe("$11.18");
  });

  it("drops the decimals of a forint amount", () => {
    setMainCurrency("HUF");
    expect(formatAmount(1000)).toBe("HUF\u00a03667");
  });

  it("uses newer rates and ignores unusable ones", () => {
    updateExchangeRates({ GBP: 2, CHF: 0, XXX: 3 });
    setMainCurrency("GBP");
    expect(formatAmount(1000)).toBe("£5");
    setMainCurrency("CHF");
    expect(formatAmount(10742)).toBe("CHF\u00a0100");
  });
});

describe("formatEstimate", () => {
  it("rounds to a whole unit of the main currency", () => {
    setMainCurrency("HUF");
    expect(formatEstimate({ low: 4700, median: 4800, high: 4900 })).toBe("~HUF\u00a017604");
  });
});

describe("formatEstimate of a wide range", () => {
  it("has no decimals after a conversion", () => {
    setMainCurrency("CHF");
    expect(formatEstimate({ low: 9900, median: 12000, high: 15900 })).toBe("CHF\u00a092 to CHF\u00a0148");
  });
});

describe("formatDifference", () => {
  it("rounds an estimated difference to whole units", () => {
    setMainCurrency("USD");
    expect(formatDifference(1000, false)).toBe("~$11");
    expect(formatDifference(1000, true)).toBe("$11.18");
  });
});

describe("formatPrice", () => {
  const francs = {
    low: 5371,
    high: 5371,
    kind: "Live",
    original: { hundredths: 5000, currency: "CHF" },
    source: { name: "SBB", note: "", as_of: null, page: null },
  } as const;

  it("shows only the amount of the source when it is in the main currency", () => {
    setMainCurrency("CHF");
    expect(formatPrice(francs)).toBe("CHF\u00a050");
  });

  it("shows the amount of the source after a converted one", () => {
    expect(formatPrice(francs)).toBe("€53.71 (50 CHF)");
    setMainCurrency("GBP");
    expect(formatPrice(francs)).toBe("£45.46 (50 CHF)");
  });
});
