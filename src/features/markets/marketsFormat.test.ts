import { describe, expect, it } from "vitest";
import type { EconomicEvent } from "../../lib/types";
import {
  dayTypeLabel,
  etDateKey,
  fmtEtDay,
  fmtEtTime,
  fmtFigure,
  groupByDay,
  impactLabel,
  nextSessionsDay,
  sessionRows,
} from "./marketsFormat";

function ev(timestamp: string, name: string): EconomicEvent {
  return {
    timestamp,
    name,
    country: "US",
    currency: "USD",
    impact: "HIGH",
    unit: "%",
    actual: null,
    estimate: "0.30",
    previous: "0.20",
    change: null,
    change_percentage: null,
  };
}

describe("New York time helpers", () => {
  it("formats times and days in ET across DST", () => {
    // 13:30 UTC = 08:30 EST (December) / 09:30 EDT (October).
    expect(fmtEtTime("2026-12-11T13:30:00Z")).toBe("08:30");
    expect(fmtEtTime("2026-10-15T13:30:00Z")).toBe("09:30");
    expect(fmtEtTime("2026-12-11T05:00:00Z")).toBe("00:00");
    expect(fmtEtDay("2026-12-11T13:30:00Z")).toBe("Fri, Dec 11");
    // 02:00 UTC on the 12th is still the 11th in New York.
    expect(etDateKey("2026-12-12T02:00:00Z")).toBe("2026-12-11");
  });

  it("returns a dash for bad timestamps", () => {
    expect(fmtEtTime("nope")).toBe("—");
    expect(fmtEtDay("nope")).toBe("—");
    expect(etDateKey("nope")).toBe("");
  });
});

describe("sessions", () => {
  const sessions = {
    after_hours: { open: "2026-12-10T21:00:00Z", close: "2026-12-11T01:00:00Z" },
    regular: { open: "2026-12-10T14:30:00Z", close: "2026-12-10T21:00:00Z" },
    pre_market: { open: "2026-12-10T09:00:00Z", close: "2026-12-10T14:30:00Z" },
    maintenance: { open: "2026-12-11T01:00:00Z", close: "2026-12-11T01:30:00Z" },
  };

  it("lists sessions in time order without maintenance", () => {
    expect(sessionRows(sessions)).toEqual([
      { label: "Pre-market", range: "04:00–09:30 ET" },
      { label: "Regular", range: "09:30–16:00 ET" },
      { label: "After hours", range: "16:00–20:00 ET" },
    ]);
    expect(sessionRows({})).toEqual([]);
  });

  it("dates the next sessions from the regular session", () => {
    expect(nextSessionsDay(sessions)).toBe("Thu, Dec 10");
    expect(nextSessionsDay({})).toBeNull();
  });

  it("labels unusual days only", () => {
    expect(dayTypeLabel("TRADING_DAY")).toBeNull();
    expect(dayTypeLabel("OTHER")).toBeNull();
    expect(dayTypeLabel("EARLY_CLOSE")).toBe("Early close");
    expect(dayTypeLabel("HOLIDAY")).toBe("Holiday");
    expect(dayTypeLabel("WEEKEND")).toBe("Weekend");
  });
});

describe("economic events", () => {
  it("shows figures exactly as sent, with their unit", () => {
    expect(fmtFigure("0.30", "%")).toBe("0.30%");
    expect(fmtFigure("215", "K")).toBe("215K");
    expect(fmtFigure("-7", "K")).toBe("−7K");
    expect(fmtFigure("52.1", "Points")).toBe("52.1 Points");
    expect(fmtFigure("4.25", null)).toBe("4.25");
    expect(fmtFigure("1.234567890123", "%")).toBe("1.234567890123%");
    expect(fmtFigure(null, "%")).toBe("—");
    expect(fmtFigure("  ", "%")).toBe("—");
  });

  it("labels impact and hides none/unknown", () => {
    expect(impactLabel("HIGH")).toBe("High");
    expect(impactLabel("MEDIUM")).toBe("Medium");
    expect(impactLabel("LOW")).toBe("Low");
    expect(impactLabel("NONE")).toBeNull();
    expect(impactLabel("OTHER")).toBeNull();
    expect(impactLabel(null)).toBeNull();
  });

  it("groups by New York date and keeps order", () => {
    const days = groupByDay([
      ev("2026-12-10T15:00:00Z", "A"),
      ev("2026-12-11T02:00:00Z", "B"), // still Dec 10 in New York
      ev("2026-12-11T13:30:00Z", "C"),
    ]);
    expect(days.map((d) => [d.label, d.events.map((e) => e.name)])).toEqual([
      ["Thu, Dec 10", ["A", "B"]],
      ["Fri, Dec 11", ["C"]],
    ]);
    expect(groupByDay([])).toEqual([]);
  });
});
