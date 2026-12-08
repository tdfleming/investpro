// Mirrors the tests in src-tauri/src/orders/validate.rs: every V-rule has a passing and a
// failing case, with the exact Rust messages.
import { describe, expect, it } from "vitest";
import type { Instrument, OrderDraft } from "../../lib/types";
import {
  type FieldErrors,
  isOtcVenue,
  looksLikeOsi,
  MSG,
  orderDraftSchema,
  type OrderDraftInput,
  stripUnusedFields,
  validateDraft,
} from "./schema";

const NOW = new Date("2026-12-07T15:00:00Z");

function stock(symbol: string, over: Partial<Instrument> = {}): Instrument {
  return {
    id: "11111111-1111-7111-8111-111111111111",
    symbol,
    instrument_type: "COMMON_STOCK",
    venue: "XNAS",
    country_of_issue: "US",
    currency: "USD",
    is_tradable: true,
    is_fractionable: true,
    is_marginable: true,
    is_liquidation_only: false,
    is_new_issue: false,
    is_ptp: false,
    is_threshold_security: false,
    is_short_prohibited: false,
    easy_to_borrow: true,
    shortable_attribute: null,
    tick_rules: [],
    ...over,
  };
}

const OSI = "TSLA  250117C00190000";
const option = (over: Partial<Instrument> = {}) =>
  stock(OSI, { instrument_type: "OPTION", venue: "OPRA", is_fractionable: false, ...over });

function limitBuy(over: Partial<OrderDraftInput> = {}): OrderDraftInput {
  return {
    draftId: "d1",
    symbol: "AAPL",
    side: "BUY",
    quantity: "1",
    orderType: "LIMIT",
    limitPrice: "100.50",
    timeInForce: "DAY",
    strategy: "SOR",
    extendedHours: false,
    source: "ticket",
    ...over,
  };
}

const check = (d: OrderDraftInput, inst: Instrument | null = stock("AAPL")): FieldErrors =>
  validateDraft(d, { instrument: inst, now: NOW });

describe("validateDraft", () => {
  it("valid limit buy has no errors", () => {
    expect(check(limitBuy())).toEqual({});
  });

  it("V-1 pass", () => {
    expect(check(limitBuy()).symbol).toBeUndefined();
  });

  it("V-1 fail: empty, unresolved, untradable", () => {
    expect(check(limitBuy({ symbol: "  " })).symbol).toBe(MSG.symbol);
    expect(check(limitBuy(), null).symbol).toBe(MSG.symbol);
    expect(check(limitBuy(), stock("AAPL", { is_tradable: false })).symbol).toBe(MSG.symbol);
  });

  it("V-2 pass", () => {
    for (const q of ["1", "0.5", "1000", " 3 "]) {
      expect(check(limitBuy({ quantity: q })).quantity, q).toBeUndefined();
    }
  });

  it("V-2 fail", () => {
    for (const q of ["", "0", "-1", "abc", "1e3", "0.000"]) {
      expect(check(limitBuy({ quantity: q })).quantity, q).toBe(MSG.quantity);
    }
  });

  it("V-3 pass: whole contracts", () => {
    expect(check(limitBuy({ symbol: OSI, quantity: "2" }), option()).quantity).toBeUndefined();
    expect(check(limitBuy({ symbol: OSI, quantity: "2.000" }), option()).quantity).toBeUndefined();
  });

  it("V-3 fail: fractional contracts", () => {
    expect(check(limitBuy({ symbol: OSI, quantity: "1.5" }), option()).quantity).toBe(
      MSG.wholeContracts,
    );
    // OSI symbol counts as an option when the type is unknown.
    expect(
      check(limitBuy({ symbol: OSI, quantity: "1.5" }), option({ instrument_type: null })).quantity,
    ).toBe(MSG.wholeContracts);
  });

  it("V-4 pass when fractionable", () => {
    expect(check(limitBuy({ quantity: "0.25" })).quantity).toBeUndefined();
  });

  it("V-4 fail when not fractionable", () => {
    const inst = stock("BRK.A", { is_fractionable: false });
    expect(check(limitBuy({ symbol: "BRK.A", quantity: "0.25" }), inst).quantity).toBe(
      "BRK.A can't be traded in fractional shares.",
    );
    expect(check(limitBuy({ symbol: "BRK.A", quantity: "3" }), inst).quantity).toBeUndefined();
  });

  it("V-5 pass", () => {
    expect(
      check(limitBuy({ orderType: "STOP_LIMIT", stopPrice: "99" })).limitPrice,
    ).toBeUndefined();
  });

  it("V-5 fail", () => {
    for (const orderType of ["LIMIT", "STOP_LIMIT"]) {
      for (const limitPrice of [undefined, "", "0", "-1", "x"]) {
        expect(
          check(limitBuy({ orderType, stopPrice: "99", limitPrice })).limitPrice,
          `${orderType} ${limitPrice}`,
        ).toBe(MSG.limitPrice);
      }
    }
  });

  it("V-6 pass and fail", () => {
    expect(check(limitBuy({ orderType: "STOP", stopPrice: "95.10" })).stopPrice).toBeUndefined();
    expect(check(limitBuy({ orderType: "STOP" })).stopPrice).toBe(MSG.stopPrice);
    expect(check(limitBuy({ orderType: "STOP_LIMIT", stopPrice: "0" })).stopPrice).toBe(
      MSG.stopPrice,
    );
  });

  it("V-7 pass", () => {
    expect(
      check(
        limitBuy({ orderType: "TRAILING_STOP", trailingOffset: "50", trailingOffsetType: "BPS" }),
      ),
    ).toEqual({});
  });

  it("V-7 fail: missing value or type", () => {
    const base = { orderType: "TRAILING_STOP" };
    expect(check(limitBuy({ ...base, trailingOffsetType: "PRICE" })).trailingOffset).toBe(
      MSG.trailingOffset,
    );
    expect(check(limitBuy({ ...base, trailingOffset: "1" })).trailingOffset).toBe(
      MSG.trailingOffset,
    );
    expect(
      check(limitBuy({ ...base, trailingOffset: "1", trailingOffsetType: "PERCENT" }))
        .trailingOffset,
    ).toBe(MSG.trailingOffset);
  });

  const tsl = {
    orderType: "TRAILING_STOP_LIMIT",
    trailingOffset: "2.00",
    trailingOffsetType: "PRICE",
  };

  it("V-8 pass: signed", () => {
    for (const limitOffset of ["0.50", "-0.50"]) {
      expect(check(limitBuy({ ...tsl, limitOffset })), limitOffset).toEqual({});
    }
  });

  it("V-8 fail: missing or zero", () => {
    for (const limitOffset of [undefined, "0", "-0.00", "abc"]) {
      expect(check(limitBuy({ ...tsl, limitOffset })).limitOffset, String(limitOffset)).toBe(
        MSG.limitOffset,
      );
    }
  });

  it("V-9 unused fields are not errors, and are stripped", () => {
    const d = limitBuy({
      orderType: "MARKET",
      limitPrice: "garbage",
      stopPrice: "-5",
      trailingOffset: "x",
      limitOffset: "0",
      expiresAt: "yesterday",
    });
    expect(check(d)).toEqual({});
    const stripped = stripUnusedFields(d as OrderDraft);
    expect(stripped).toEqual({
      draftId: "d1",
      symbol: "AAPL",
      side: "BUY",
      quantity: "1",
      orderType: "MARKET",
      timeInForce: "DAY",
      strategy: "SOR",
      extendedHours: false,
      source: "ticket",
    });
  });

  it("V-9 keeps used fields", () => {
    const d: OrderDraft = {
      draftId: "d1",
      symbol: OSI,
      side: "SELL",
      quantity: "1",
      orderType: "TRAILING_STOP_LIMIT",
      limitPrice: "5",
      trailingOffset: "2.00",
      trailingOffsetType: "PRICE",
      limitOffset: "0.50",
      timeInForce: "GOOD_TILL_DATE",
      expiresAt: "2030-01-01T00:00:00Z",
      strategy: "DMA",
      dmaDestination: "XNAS",
      strategyStartAt: "2030-01-01T00:00:00Z",
      extendedHours: false,
      source: "omni",
    };
    const s = stripUnusedFields(d);
    expect(s.symbol).toBe(OSI);
    expect(s.limitPrice).toBeUndefined();
    expect(s.trailingOffset).toBe("2.00");
    expect(s.trailingOffsetType).toBe("PRICE");
    expect(s.limitOffset).toBe("0.50");
    expect(s.expiresAt).toBe("2030-01-01T00:00:00Z");
    expect(s.dmaDestination).toBe("XNAS");
    expect(s.strategyStartAt).toBeUndefined();
  });

  it("V-10 pass", () => {
    const gtd = { timeInForce: "GOOD_TILL_DATE" };
    expect(check(limitBuy({ ...gtd, expiresAt: "2026-12-08T21:00:00Z" }))).toEqual({});
    expect(check(limitBuy({ ...gtd, expiresAt: "2026-12-07T10:00:01-05:00" }))).toEqual({});
  });

  it("V-10 fail", () => {
    for (const expiresAt of [
      undefined,
      "",
      "2026-12-07T15:00:00Z",
      "2026-12-06T21:00:00Z",
      "2026-12-08",
      "not a date",
    ]) {
      expect(
        check(limitBuy({ timeInForce: "GOOD_TILL_DATE", expiresAt })).expiresAt,
        String(expiresAt),
      ).toBe(MSG.expiresAt);
    }
  });

  it("V-11 pass with market or limit", () => {
    for (const strategy of ["VWAP", "TWAP"]) {
      for (const orderType of ["MARKET", "LIMIT"]) {
        expect(check(limitBuy({ strategy, orderType }))).toEqual({});
      }
    }
  });

  it("V-11 fail with other types", () => {
    expect(check(limitBuy({ strategy: "TWAP", orderType: "STOP", stopPrice: "90" })).strategy).toBe(
      MSG.vwapTwapType,
    );
  });

  it("V-12 pass with limit", () => {
    expect(check(limitBuy({ strategy: "DMA", dmaDestination: "XNAS" }))).toEqual({});
  });

  it("V-12 fail with market", () => {
    expect(
      check(limitBuy({ strategy: "DMA", dmaDestination: "XNAS", orderType: "MARKET" })).strategy,
    ).toBe(MSG.dmaType);
  });

  it("V-13 strategy needs DAY", () => {
    expect(check(limitBuy({ strategy: "VWAP" })).timeInForce).toBeUndefined();
    expect(check(limitBuy({ strategy: "VWAP", timeInForce: "GOOD_TILL_CANCEL" })).timeInForce).toBe(
      MSG.strategyDay,
    );
    expect(
      check(limitBuy({ strategy: "SOR", timeInForce: "GOOD_TILL_CANCEL" })).timeInForce,
    ).toBeUndefined();
  });

  it("V-14 strategy can't use extended hours", () => {
    const dma = { strategy: "DMA", dmaDestination: "XNAS" };
    expect(check(limitBuy(dma)).extendedHours).toBeUndefined();
    expect(check(limitBuy({ ...dma, extendedHours: true })).extendedHours).toBe(
      MSG.strategyExtHours,
    );
    expect(check(limitBuy({ extendedHours: true })).extendedHours).toBeUndefined();
  });

  it("V-15 pass: OTC with SOR", () => {
    expect(check(limitBuy(), stock("ABCDF", { venue: "OTCM" }))).toEqual({});
  });

  it("V-15 fail: OTC with another strategy", () => {
    for (const venue of ["OTCM", "PINX", "ootc"]) {
      expect(check(limitBuy({ strategy: "VWAP" }), stock("ABCDF", { venue })).strategy).toBe(
        MSG.otcSor,
      );
    }
    expect(check(limitBuy({ strategy: "VWAP" })).strategy).toBeUndefined();
  });

  it("V-16 pass", () => {
    for (const limitPrice of ["100", "100.1234", "100.12340000"]) {
      expect(check(limitBuy({ limitPrice })).limitPrice, limitPrice).toBeUndefined();
    }
  });

  it("V-16 fail", () => {
    expect(check(limitBuy({ limitPrice: "100.12345" })).limitPrice).toBe(MSG.decimals);
    expect(check(limitBuy({ orderType: "STOP", stopPrice: "0.00001" })).stopPrice).toBe(
      MSG.decimals,
    );
  });

  it("V-16 tick rules take precedence", () => {
    const inst = option({
      tick_rules: [
        { start_price: "0", end_price: "3.00", tick_size: "0.05" },
        { start_price: "3.00", end_price: null, tick_size: "0.10" },
      ],
    });
    const cases: [string, boolean][] = [
      ["2.95", true],
      ["2.97", false],
      ["3.00", true],
      ["3.05", false],
      ["12.30", true],
    ];
    for (const [limitPrice, ok] of cases) {
      expect(
        check(limitBuy({ symbol: OSI, limitPrice }), inst).limitPrice === undefined,
        limitPrice,
      ).toBe(ok);
    }
  });

  it("V-18 pass and fail", () => {
    expect(
      check(limitBuy({ strategy: "DMA", dmaDestination: "XNAS" })).dmaDestination,
    ).toBeUndefined();
    for (const dmaDestination of [undefined, "", "   "]) {
      expect(check(limitBuy({ strategy: "DMA", dmaDestination })).dmaDestination).toBe(
        MSG.dmaDestination,
      );
    }
  });

  it("collects all field errors at once", () => {
    const e = check(
      limitBuy({
        symbol: "",
        quantity: "0",
        limitPrice: undefined,
        strategy: "DMA",
        timeInForce: "GOOD_TILL_DATE",
        extendedHours: true,
      }),
      null,
    );
    for (const f of [
      "symbol",
      "quantity",
      "limitPrice",
      "expiresAt",
      "timeInForce",
      "extendedHours",
      "dmaDestination",
    ]) {
      expect(e[f], f).toBeDefined();
    }
  });

  it("unknown enum values are field errors", () => {
    const e = check(
      limitBuy({ side: "SHORT", orderType: "ICEBERG", timeInForce: "GTX", strategy: "ALGO" }),
    );
    expect(e.side).toBe(MSG.side);
    expect(e.orderType).toBe(MSG.orderType);
    expect(e.timeInForce).toBe(MSG.timeInForce);
    expect(e.strategy).toBe(MSG.strategy);
  });
});

describe("messages match SAFETY.md §2 exactly", () => {
  it("has the documented text", () => {
    expect(MSG).toMatchObject({
      symbol: "Choose a tradable symbol.",
      quantity: "Enter a quantity greater than 0.",
      wholeContracts: "Options trade in whole contracts.",
      limitPrice: "Required for limit orders.",
      stopPrice: "Required for stop orders.",
      trailingOffset: "Required for trailing orders.",
      limitOffset: "Required for trailing stop-limit orders.",
      expiresAt: "Pick a future expiry date and time.",
      vwapTwapType: "VWAP and TWAP work with market or limit orders only.",
      dmaType: "DMA works with limit orders only.",
      strategyDay: "This strategy needs a Day order.",
      strategyExtHours: "This strategy can't trade outside regular hours.",
      otcSor: "OTC stocks only support smart routing (SOR).",
      decimals: "Too many decimal places.",
      dmaDestination: "DMA needs a destination.",
    });
  });
});

describe("orderDraftSchema (zod)", () => {
  const schema = orderDraftSchema({ instrument: stock("AAPL"), now: NOW });

  it("parses a valid draft into a typed OrderDraft", () => {
    const r = schema.safeParse(limitBuy({ trailingOffsetType: "garbage" }));
    expect(r.success).toBe(true);
    if (r.success) {
      expect(r.data.side).toBe("BUY");
      expect(r.data.trailingOffsetType).toBeUndefined();
    }
  });

  it("reports every field error with the Rust message and path", () => {
    const r = schema.safeParse(limitBuy({ quantity: "0", limitPrice: "1.23456" }));
    expect(r.success).toBe(false);
    if (!r.success) {
      const byPath = Object.fromEntries(r.error.issues.map((i) => [i.path.join("."), i.message]));
      expect(byPath).toEqual({ quantity: MSG.quantity, limitPrice: MSG.decimals });
    }
  });

  it("rejects unknown enum values", () => {
    const r = schema.safeParse(limitBuy({ side: "SHORT" }));
    expect(r.success).toBe(false);
    if (!r.success) expect(r.error.issues[0]?.message).toBe(MSG.side);
  });
});

describe("helpers", () => {
  it("looksLikeOsi", () => {
    expect(looksLikeOsi("TSLA  250117C00190000")).toBe(true);
    expect(looksLikeOsi("SPY   261218P00500000")).toBe(true);
    expect(looksLikeOsi("TSLA 250117C00190000")).toBe(false);
    expect(looksLikeOsi("AAPL")).toBe(false);
    expect(looksLikeOsi("TSLA  250117X00190000")).toBe(false);
  });

  it("isOtcVenue", () => {
    expect(isOtcVenue("OTCM")).toBe(true);
    expect(isOtcVenue("pinx")).toBe(true);
    expect(isOtcVenue("XNAS")).toBe(false);
  });
});
