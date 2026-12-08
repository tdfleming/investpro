import { describe, expect, it } from "vitest";
import type { MarketDataSnapshot } from "../../lib/types";
import { currentPrice, estimateOrder, exactToString, NOTE_LIMIT, NOTE_MARKET } from "./estimate";

function snap(bid: string, ask: string, last = "100.00"): MarketDataSnapshot {
  return {
    instrument_id: "x",
    symbol: "XLE",
    session: { ohlv_applicable: true },
    last_quote: { bid, ask, bid_size: 300, ask_size: 500 },
    last_trade: { price: last, size: 1 },
    short_sale_restricted: false,
  };
}

describe("estimateOrder (UI_SPEC §5.4 item 10)", () => {
  it("limit buy: qty × limit, BP after subtracts it exactly", () => {
    const e = estimateOrder({
      side: "BUY",
      quantity: "40",
      orderType: "LIMIT",
      limitPrice: "89.40",
      snapshot: undefined,
      isOption: false,
      buyingPower: "10000.00",
    });
    expect(e.label).toBe("Estimated cost");
    expect(e.amount).toBe("3576.00");
    expect(e.buyingPowerAfter).toBe("6424.00");
    expect(e.note).toBe(NOTE_LIMIT);
  });

  it("market sell uses the bid and the current-price note", () => {
    const e = estimateOrder({
      side: "SELL",
      quantity: "0.5",
      orderType: "MARKET",
      snapshot: snap("89.11", "89.13"),
      isOption: false,
    });
    expect(e.label).toBe("Estimated proceeds");
    expect(e.amount).toBe("44.555");
    expect(e.buyingPowerAfter).toBeNull();
    expect(e.note).toBe(NOTE_MARKET);
  });

  it("options multiply by 100", () => {
    const e = estimateOrder({
      side: "BUY",
      quantity: "2",
      orderType: "LIMIT",
      limitPrice: "1.25",
      snapshot: undefined,
      isOption: true,
    });
    expect(e.amount).toBe("250.00");
  });

  it("no amount until there is a quantity and a price", () => {
    const base = { side: "BUY", orderType: "LIMIT", snapshot: undefined, isOption: false } as const;
    expect(estimateOrder({ ...base, quantity: "", limitPrice: "1" }).amount).toBeNull();
    expect(estimateOrder({ ...base, quantity: "1", limitPrice: "" }).amount).toBeNull();
    expect(estimateOrder({ ...base, quantity: "1", orderType: "MARKET" }).amount).toBeNull();
  });

  it("exactToString keeps every digit", () => {
    expect(exactToString({ negative: false, digits: 5n, scale: 3 })).toBe("0.005");
    expect(exactToString({ negative: true, digits: 12345n, scale: 2 })).toBe("-123.45");
    expect(exactToString({ negative: true, digits: 0n, scale: 0 })).toBe("0");
  });

  it("currentPrice: ask for buy, bid for sell, last as fallback", () => {
    expect(currentPrice("BUY", snap("1.00", "1.10"))).toBe("1.10");
    expect(currentPrice("SELL", snap("1.00", "1.10"))).toBe("1.00");
    const noQuote = { ...snap("1", "1", "1.05"), last_quote: null };
    expect(currentPrice("BUY", noQuote)).toBe("1.05");
    expect(currentPrice("BUY", undefined)).toBeNull();
  });
});
