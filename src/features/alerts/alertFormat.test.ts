import { describe, expect, it } from "vitest";
import {
  conditionText,
  firedValueText,
  lastFiredText,
  repeatText,
  statusOf,
  subjectText,
} from "./alertFormat";

describe("alert display text", () => {
  it("condition per kind", () => {
    expect(conditionText({ kind: "price_above", value: "215.5" })).toBe("Price above 215.50");
    expect(conditionText({ kind: "price_below", value: "0.0525" })).toBe("Price below 0.0525");
    expect(conditionText({ kind: "pct_move", value: "5" })).toBe("Moves 5% from previous close");
    expect(conditionText({ kind: "position_pnl_above", value: "1000" })).toBe(
      "P&L above $1,000.00",
    );
    expect(conditionText({ kind: "position_pnl_below", value: "-500" })).toBe("P&L below −$500.00");
  });

  it("subject keeps OSI spaces and falls back to Portfolio", () => {
    expect(subjectText({ symbol: "TSLA  270115C00250000" })).toBe("TSLA  270115C00250000");
    expect(subjectText({})).toBe("Portfolio");
  });

  it("status: On / Fired (once rule that fired) / Off", () => {
    expect(statusOf({ enabled: true, repeat: "once" }).label).toBe("On");
    expect(
      statusOf({ enabled: false, repeat: "once", lastFiredAt: "2026-12-08T15:00:00Z" }).label,
    ).toBe("Fired");
    expect(
      statusOf({ enabled: false, repeat: "every_time", lastFiredAt: "2026-12-08T15:00:00Z" }).label,
    ).toBe("Off");
    expect(repeatText({ repeat: "every_time" })).toBe("Every time");
  });

  it("last fired: time and the value that fired it", () => {
    expect(lastFiredText({ kind: "price_above" })).toBe("—");
    const at = "2026-12-08T15:04:05.000Z";
    const text = lastFiredText({ kind: "price_above", lastFiredAt: at, lastValue: "215.1" });
    expect(text).toMatch(/^Dec \d{1,2} \d{2}:\d{2}:05 · 215\.10$/);
    expect(firedValueText("pct_move", "5.123")).toBe("+5.12%");
    expect(firedValueText("position_pnl_below", "-612.345")).toBe("−$612.35");
  });
});
