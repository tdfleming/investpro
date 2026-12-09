import { describe, expect, it } from "vitest";
import {
  modifyChangeText,
  modifyChanges,
  parseAction,
  prefillOrderLine,
  timeframeToInterval,
} from "./actionFormat";

describe("prefillOrderLine", () => {
  it("formats a limit order without floats", () => {
    expect(
      prefillOrderLine({
        symbol: "AAPL",
        side: "BUY",
        quantity: "1",
        order_type: "LIMIT",
        time_in_force: "DAY",
        limit_price: "150.00",
      }),
    ).toBe("BUY 1 AAPL LMT 150.00 DAY");
  });

  it("keeps OSI symbols exact (two spaces) and handles stop-limits", () => {
    expect(
      prefillOrderLine({
        symbol: "TSLA  250117C00190000",
        side: "SELL",
        quantity: "2",
        order_type: "STOP_LIMIT",
        time_in_force: "GOOD_TILL_CANCEL",
        stop_price: "4.1",
        limit_price: "4.0500",
      }),
    ).toBe("SELL 2 TSLA  250117C00190000 STP LMT 4.10 / 4.05 GTC");
  });

  it("market orders have no price", () => {
    expect(
      prefillOrderLine({
        symbol: "MSFT",
        side: "BUY",
        quantity: "10",
        order_type: "MARKET",
        time_in_force: "DAY",
      }),
    ).toBe("BUY 10 MSFT MKT DAY");
  });
});

describe("modify helpers", () => {
  it("maps API fields to replace changes, leaving the rest unchanged", () => {
    expect(modifyChanges({ order_id: "o-1", limit_price: "178.00", quantity: null })).toEqual({
      limitPrice: "178.00",
    });
    expect(
      modifyChanges({ order_id: "o-1", trailing_offset: "2", trailing_offset_type: "BPS" }),
    ).toEqual({ trailingOffset: "2", trailingOffsetType: "BPS" });
    expect(modifyChangeText({ order_id: "o-1", quantity: "5", limit_price: "178" })).toBe(
      "Qty 5 · Limit 178.00",
    );
  });
});

describe("timeframeToInterval", () => {
  it("maps Omni ranges to chart bar intervals", () => {
    expect(timeframeToInterval("1D")).toBe("5");
    expect(timeframeToInterval("1W")).toBe("60");
    expect(timeframeToInterval("1M")).toBe("D");
    expect(timeframeToInterval("1Y")).toBe("D");
    expect(timeframeToInterval("5Y")).toBe("W");
    expect(timeframeToInterval(null)).toBeUndefined();
    expect(timeframeToInterval("weird")).toBeUndefined();
  });
});

describe("parseAction", () => {
  it("narrows by key", () => {
    expect(parseAction({ open_chart: { symbol: "AAPL" } }).kind).toBe("open_chart");
    expect(parseAction({ open_screener: { filters: [] } }).kind).toBe("open_screener");
    expect(parseAction({ prefill_order: { action_type: "CANCEL", orders: [] } }).kind).toBe(
      "prefill_order",
    );
  });
});
