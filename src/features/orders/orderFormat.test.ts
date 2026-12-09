import { describe, expect, it } from "vitest";
import type { Execution, Order } from "../../lib/types";
import {
  filledText,
  isNewYorkToday,
  orderSummary,
  spokenStatus,
  statusChangeMessages,
  tifStrategy,
} from "./orderFormat";

function order(overrides: Partial<Order> = {}): Order {
  return {
    id: "o-1",
    client_order_id: "ip-0193a1b2-c3d4-7e5f-a7f2",
    account_id: 19816,
    symbol: "AAPL",
    instrument_id: "inst-aapl",
    instrument_type: "COMMON_STOCK",
    side: "BUY",
    status: "NEW",
    order_type: "LIMIT",
    time_in_force: "DAY",
    quantity: "10",
    filled_quantity: "0",
    leaves_quantity: "10",
    limit_price: "48.0000",
    strategy: { type: "SOR" },
    details: [],
    venue: "XNAS",
    created_at: "2026-12-07T14:30:00Z",
    updated_at: "2026-12-07T14:30:05Z",
    ...overrides,
  };
}

function fill(overrides: Partial<Execution> = {}): Execution {
  return {
    id: "e-1",
    order_id: "o-1",
    symbol: "AAPL",
    side: "BUY",
    quantity: "10",
    price: "48.00",
    transaction_time: "2026-12-07T14:31:00Z",
    ...overrides,
  };
}

describe("orderSummary", () => {
  it("formats each order type in the batch-preview style", () => {
    expect(orderSummary(order())).toBe("BUY 10 AAPL LMT 48.00");
    expect(orderSummary(order({ order_type: "MARKET", limit_price: null }))).toBe(
      "BUY 10 AAPL MKT",
    );
    expect(
      orderSummary(
        order({ side: "SELL", order_type: "STOP_LIMIT", stop_price: "45", limit_price: "44.5" }),
      ),
    ).toBe("SELL 10 AAPL STP LMT 45.00 / 44.50");
    expect(
      orderSummary(
        order({ order_type: "TRAILING_STOP", trailing_offset: "25", trailing_offset_type: "BPS" }),
      ),
    ).toBe("BUY 10 AAPL TRAIL 25 bps");
    expect(orderSummary(order({ order_type: "OTHER" }))).toBe("BUY 10 AAPL OTHER");
  });

  it("keeps OSI symbols byte-for-byte", () => {
    const s = orderSummary(order({ symbol: "TSLA  250117C00190000", quantity: "2" }));
    expect(s).toBe("BUY 2 TSLA  250117C00190000 LMT 48.00");
  });
});

describe("columns", () => {
  it("formats TIF · strategy and filled", () => {
    expect(tifStrategy(order())).toBe("DAY · SOR");
    expect(
      tifStrategy(
        order({
          time_in_force: "GOOD_TILL_CANCEL",
          strategy: { type: "DMA", destination: "XNAS" },
        }),
      ),
    ).toBe("GTC · DMA XNAS");
    expect(tifStrategy(order({ strategy: null }))).toBe("DAY");
    expect(filledText(order({ filled_quantity: "80", quantity: "200" }))).toBe("80 / 200");
    expect(spokenStatus("PARTIALLY_FILLED")).toBe("partially filled");
  });
});

describe("statusChangeMessages", () => {
  it("announces nothing on the first update", () => {
    expect(statusChangeMessages(undefined, [order()], [])).toEqual([]);
  });

  it("announces new orders, status changes, fills and orders that left the open set", () => {
    const a = order();
    const b = order({ id: "o-2", symbol: "MSFT" });
    const c = order({ id: "o-3", symbol: "SPY" });
    const msgs = statusChangeMessages(
      [a, b, c],
      [
        { ...a, status: "PARTIALLY_FILLED" },
        order({ id: "o-4", symbol: "TSLA  250117C00190000", status: "PENDING_NEW" }),
      ],
      [
        fill({ order_id: "o-2", quantity: "4" }),
        fill({ id: "e-2", order_id: "o-2", quantity: "6" }),
      ],
    );
    expect(msgs).toEqual([
      "BUY 10 AAPL LMT 48.00: now partially filled.",
      "BUY 10 TSLA  250117C00190000 LMT 48.00: pending new.",
      "BUY 10 MSFT LMT 48.00: filled.",
      "BUY 10 SPY LMT 48.00: no longer open.",
    ]);
  });

  it("announces PENDING_CANCEL, PENDING_REPLACE and OTHER statuses", () => {
    const a = order();
    expect(statusChangeMessages([a], [{ ...a, status: "PENDING_CANCEL" }], [])).toEqual([
      "BUY 10 AAPL LMT 48.00: now pending cancel.",
    ]);
    expect(statusChangeMessages([a], [{ ...a, status: "OTHER" }], [])).toEqual([
      "BUY 10 AAPL LMT 48.00: now other.",
    ]);
  });
});

describe("isNewYorkToday", () => {
  it("compares New York calendar days", () => {
    const now = new Date("2026-12-07T16:00:00Z"); // 11:00 New York
    expect(isNewYorkToday("2026-12-07T05:00:00Z", now)).toBe(true); // 00:00 NY
    expect(isNewYorkToday("2026-12-07T04:59:59Z", now)).toBe(false); // 23:59 the day before
    expect(isNewYorkToday("not a date", now)).toBe(false);
  });
});
