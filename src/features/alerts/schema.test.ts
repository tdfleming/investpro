import { describe, expect, it } from "vitest";
import type { AlertRule } from "../../lib/types";
import {
  MSG,
  alertFormSchema,
  emptyAlertForm,
  toAlertInput,
  toggledInput,
  valueError,
  type AlertFormValues,
} from "./schema";

const AAPL_ID = "a1a2a3a4-b1b2-c1c2-d1d2-d3d4d5d6d7d8";

function values(over: Partial<AlertFormValues> = {}): AlertFormValues {
  return { ...emptyAlertForm(), instrumentId: AAPL_ID, symbol: "AAPL", value: "215", ...over };
}

function issues(v: AlertFormValues): Record<string, string> {
  const r = alertFormSchema.safeParse(v);
  if (r.success) return {};
  return Object.fromEntries(r.error.issues.map((i) => [i.path.join("."), i.message]));
}

describe("alert value rules (mirror src-tauri/src/alerts.rs validate_input)", () => {
  it("prices: > 0, at most 4 decimals", () => {
    expect(valueError("price_above", "215.1234")).toBeNull();
    expect(valueError("price_below", "0")).toBe(MSG.pricePositive);
    expect(valueError("price_above", "1.23456")).toBe(MSG.priceDecimals);
    expect(valueError("price_above", "1.50000")).toBeNull();
    expect(valueError("price_above", "")).toBe(MSG.value);
    expect(valueError("price_above", "1e3")).toBe(MSG.value);
  });

  it("% move: > 0, at most 2 decimals", () => {
    expect(valueError("pct_move", "5")).toBeNull();
    expect(valueError("pct_move", "-5")).toBe(MSG.pctPositive);
    expect(valueError("pct_move", "5.125")).toBe(MSG.twoDecimals);
  });

  it("P&L: any sign, at most 2 decimals", () => {
    expect(valueError("position_pnl_below", "-500.25")).toBeNull();
    expect(valueError("position_pnl_above", "0")).toBeNull();
    expect(valueError("position_pnl_above", "1.001")).toBe(MSG.twoDecimals);
  });

  it("market rules need a symbol; P&L rules may be portfolio-wide", () => {
    expect(issues(values())).toEqual({});
    expect(issues(values({ instrumentId: "", symbol: "" }))).toEqual({
      instrumentId: MSG.instrument,
    });
    expect(
      issues(values({ kind: "position_pnl_above", instrumentId: "", symbol: "", value: "100" })),
    ).toEqual({});
  });

  it("instrument ids must be UUIDs (mirrors Rust is_uuid)", () => {
    expect(issues(values({ instrumentId: "AAPL" }))).toEqual({ instrumentId: MSG.instrument });
    expect(issues(values({ instrumentId: AAPL_ID.split("-").join("") }))).toEqual({
      instrumentId: MSG.instrument,
    });
    expect(
      issues(values({ kind: "position_pnl_above", instrumentId: "x", symbol: "X", value: "1" })),
    ).toEqual({ instrumentId: MSG.instrument });
  });
});

describe("toAlertInput", () => {
  it("keeps the threshold a string and the symbol exact", () => {
    const osi = "TSLA  270115C00250000";
    expect(toAlertInput(values({ symbol: osi, value: "1.50", repeat: "every_time" }))).toEqual({
      instrumentId: AAPL_ID,
      symbol: osi,
      kind: "price_above",
      value: "1.50",
      repeat: "every_time",
      enabled: true,
    });
  });

  it("omits the instrument for a portfolio rule and passes the id when editing", () => {
    expect(
      toAlertInput(
        values({ kind: "position_pnl_below", instrumentId: "", symbol: "", value: "-500" }),
        "id-1",
      ),
    ).toEqual({
      id: "id-1",
      kind: "position_pnl_below",
      value: "-500",
      repeat: "once",
    });
  });

  it("an edit leaves enabled to Rust (keeps the current state)", () => {
    expect(toAlertInput(values(), "id-1")).not.toHaveProperty("enabled");
    expect(toAlertInput(values())).toHaveProperty("enabled", true);
  });

  it("toggledInput flips enabled and keeps everything else", () => {
    const rule: AlertRule = {
      id: "r1",
      instrumentId: AAPL_ID,
      symbol: "AAPL",
      kind: "pct_move",
      value: "5",
      repeat: "every_time",
      enabled: true,
      lastFiredAt: "2026-12-08T15:00:00.000Z",
      lastValue: "5.10",
      createdAt: "2026-12-08T14:00:00.000Z",
      updatedAt: "2026-12-08T15:00:00.000Z",
    };
    expect(toggledInput(rule)).toEqual({
      id: "r1",
      instrumentId: AAPL_ID,
      symbol: "AAPL",
      kind: "pct_move",
      value: "5",
      repeat: "every_time",
      enabled: false,
    });
  });
});
