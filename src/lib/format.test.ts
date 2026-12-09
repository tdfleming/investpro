import { describe, expect, it } from "vitest";
import {
  daysUntil,
  fmtAccount,
  fmtAgo,
  fmtClientId,
  fmtCompact,
  fmtCompactMoney,
  fmtFixed,
  fmtMoney,
  fmtPct,
  fmtPctRaw,
  fmtPrice,
  fmtQty,
  fmtSignedMoney,
  fmtTime,
  parseJwtExpiryDate,
} from "./format";

const MINUS = "\u2212";

describe("fmtFixed", () => {
  it("rounds half-up to a fixed number of places", () => {
    expect(fmtFixed("0.4812", 2)).toBe("0.48");
    expect(fmtFixed("0.485", 2)).toBe("0.49");
    expect(fmtFixed("-0.4812", 2)).toBe(`${MINUS}0.48`);
    expect(fmtFixed("1", 2)).toBe("1.00");
    expect(fmtFixed("12.5", 0)).toBe("13");
  });

  it("never shows a negative zero and rejects junk", () => {
    expect(fmtFixed("-0.001", 2)).toBe("0.00");
    expect(fmtFixed("abc", 2)).toBe("\u2014");
  });
});

describe("fmtMoney", () => {
  it("formats UI_SPEC §2 examples", () => {
    expect(fmtMoney("148203.17")).toBe("$148,203.17");
    expect(fmtMoney("-3564.8")).toBe(`${MINUS}$3,564.80`);
  });

  it("handles zero, negative zero, rounding, and very large values", () => {
    expect(fmtMoney("0")).toBe("$0.00");
    expect(fmtMoney("-0.00")).toBe("$0.00");
    expect(fmtMoney("-0.001")).toBe("$0.00");
    expect(fmtMoney("999.995")).toBe("$1,000.00");
    expect(fmtMoney("99999999999999999.99")).toBe("$99,999,999,999,999,999.99");
    expect(fmtMoney("not-a-number")).toBe("—");
  });
});

describe("fmtSignedMoney", () => {
  it("adds + for positive, − for negative, and no sign for zero", () => {
    expect(fmtSignedMoney("1204.55")).toBe("+$1,204.55");
    expect(fmtSignedMoney("-3564.8")).toBe(`${MINUS}$3,564.80`);
    expect(fmtSignedMoney("0")).toBe("$0.00");
    expect(fmtSignedMoney("-0.00")).toBe("$0.00");
    expect(fmtSignedMoney("1000000000.126")).toBe("+$1,000,000,000.13");
  });
});

describe("fmtPrice", () => {
  it("keeps at least 2 decimals and up to 4 when non-zero", () => {
    expect(fmtPrice("212.4800")).toBe("212.48");
    expect(fmtPrice("0.0525")).toBe("0.0525");
    expect(fmtPrice("0.0520")).toBe("0.052");
    expect(fmtPrice("212")).toBe("212.00");
    expect(fmtPrice("0")).toBe("0.00");
    expect(fmtPrice("1234.56789")).toBe("1,234.5679");
    expect(fmtPrice("-1.2500")).toBe(`${MINUS}1.25`);
  });
});

describe("fmtQty", () => {
  it("strips trailing zeros and adds thousands commas", () => {
    expect(fmtQty("120")).toBe("120");
    expect(fmtQty("0.5")).toBe("0.5");
    expect(fmtQty("1200.5000")).toBe("1,200.5");
    expect(fmtQty("1000000")).toBe("1,000,000");
    expect(fmtQty("-40")).toBe(`${MINUS}40`);
    expect(fmtQty("0.000")).toBe("0");
    expect(fmtQty("-0.0")).toBe("0");
  });
});

describe("fmtPct and fmtPctRaw", () => {
  it("shifts ratio by 100 in fmtPct with sign", () => {
    expect(fmtPct("0.0065")).toBe("+0.65%");
    expect(fmtPct("-0.0125")).toBe(`${MINUS}1.25%`);
    expect(fmtPct("0")).toBe("0.00%");
    expect(fmtPct("1.23456")).toBe("+123.46%");
    expect(fmtPct("-0.00005")).toBe(`${MINUS}0.01%`);
  });

  it("formats already-scaled percentages in fmtPctRaw", () => {
    expect(fmtPctRaw("2.2780")).toBe("+2.28%");
    expect(fmtPctRaw("-0.8621")).toBe(`${MINUS}0.86%`);
    expect(fmtPctRaw("0.00")).toBe("0.00%");
  });
});

describe("fmtTime and fmtAgo", () => {
  it("formats local HH:MM:SS", () => {
    const d = new Date(2026, 11, 4, 9, 5, 7);
    expect(fmtTime(d.toISOString())).toBe("09:05:07");
    expect(fmtTime("invalid")).toBe("—");
  });

  it("formats relative durations with and without 'ago'", () => {
    const now = Date.parse("2026-12-04T15:00:00Z");
    expect(fmtAgo("2026-12-04T14:59:58Z", now)).toBe("2s ago");
    expect(fmtAgo("2026-12-04T14:59:19Z", now, false)).toBe("41s");
    expect(fmtAgo("2026-12-04T14:57:00Z", now, false)).toBe("3m");
    expect(fmtAgo("2026-12-04T14:00:00Z", now, false)).toBe("1h");
    expect(fmtAgo("2026-12-02T15:00:00Z", now, false)).toBe("2d");
    // Clock skew in the future clamps to 0s.
    expect(fmtAgo("2026-12-04T15:00:10Z", now)).toBe("0s ago");
  });
});

describe("fmtAccount and fmtClientId", () => {
  it("masks account ids to last 4 digits", () => {
    expect(fmtAccount(19816)).toBe("••••9816");
    expect(fmtAccount("22070")).toBe("••••2070");
    expect(fmtAccount(42)).toBe("••••42");
  });

  it("shortens client ids to first 7 + ellipsis + last 4", () => {
    expect(fmtClientId("ip-0193abcdef1234a7f2")).toBe("ip-0193…a7f2");
    expect(fmtClientId("short-id")).toBe("short-id");
  });
});

describe("JWT expiry helpers", () => {
  it("extracts YYYY-MM-DD from JWT exp claim and returns null otherwise", () => {
    const payload = btoa(
      JSON.stringify({ exp: Math.floor(Date.parse("2027-01-03T12:00:00Z") / 1000) }),
    )
      .replace(/\+/g, "-")
      .replace(/\//g, "_")
      .replace(/=+$/, "");
    expect(parseJwtExpiryDate(`eyJhbGciOiJub25lIn0.${payload}.sig`)).toBe("2027-01-03");
    expect(parseJwtExpiryDate("not-a-jwt")).toBeNull();
  });

  it("computes daysUntil", () => {
    const now = Date.parse("2026-12-04T00:00:00Z");
    expect(daysUntil("2026-12-09T00:00:00Z", now)).toBe(5);
    expect(daysUntil("2026-12-01T00:00:00Z", now)).toBe(0);
  });
});

describe("fmtCompact / fmtCompactMoney", () => {
  it("compacts from a million using string digits only", () => {
    expect(fmtCompact("29943000000")).toBe("29.94B");
    expect(fmtCompact("-2600000000")).toBe("−2.60B");
    expect(fmtCompact("999999")).toBeNull();
    expect(fmtCompactMoney("352583000000")).toBe("$352.58B");
    expect(fmtCompactMoney("-23000000000")).toBe("−$23.00B");
    expect(fmtCompactMoney("1.5")).toBeNull();
    expect(fmtCompactMoney("n/a")).toBeNull();
  });
});
