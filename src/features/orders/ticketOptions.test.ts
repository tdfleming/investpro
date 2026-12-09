import { describe, expect, it } from "vitest";
import type { Instrument } from "../../lib/types";
import { MSG } from "./schema";
import {
  extendedHoursDisabledReason,
  orderTypeOptions,
  strategyDisabledReason,
  strategyOptions,
  tifOptions,
} from "./ticketOptions";

const base = {
  orderType: "LIMIT",
  timeInForce: "DAY",
  extendedHours: false,
  instrument: null,
} as const;

function otc(): Instrument {
  return {
    id: "otc",
    symbol: "ABCD",
    instrument_type: "COMMON_STOCK",
    venue: "OTCM",
    country_of_issue: "US",
    currency: "USD",
    is_tradable: true,
    is_fractionable: false,
    is_marginable: false,
    is_liquidation_only: false,
    is_new_issue: false,
    is_ptp: false,
    is_threshold_security: false,
    is_short_prohibited: false,
    easy_to_borrow: false,
    tick_rules: [],
  };
}

describe("strategy disable rules (SAFETY.md V-11…V-15)", () => {
  it("SOR is always allowed", () => {
    expect(strategyDisabledReason("SOR", { ...base, orderType: "TRAILING_STOP" })).toBeNull();
    expect(strategyDisabledReason("SOR", { ...base, instrument: otc() })).toBeNull();
  });

  it("VWAP/TWAP only with market or limit (V-11)", () => {
    expect(strategyDisabledReason("VWAP", base)).toBeNull();
    expect(strategyDisabledReason("TWAP", { ...base, orderType: "MARKET" })).toBeNull();
    expect(strategyDisabledReason("VWAP", { ...base, orderType: "STOP" })).toBe(MSG.vwapTwapType);
    expect(strategyDisabledReason("TWAP", { ...base, orderType: "STOP_LIMIT" })).toBe(
      MSG.vwapTwapType,
    );
  });

  it("DMA only with limit (V-12)", () => {
    expect(strategyDisabledReason("DMA", base)).toBeNull();
    expect(strategyDisabledReason("DMA", { ...base, orderType: "MARKET" })).toBe(MSG.dmaType);
  });

  it("algos need Day and regular hours (V-13, V-14)", () => {
    for (const s of ["VWAP", "TWAP", "DMA"] as const) {
      expect(strategyDisabledReason(s, { ...base, timeInForce: "GOOD_TILL_CANCEL" })).toBe(
        MSG.strategyDay,
      );
      expect(strategyDisabledReason(s, { ...base, extendedHours: true })).toBe(
        MSG.strategyExtHours,
      );
    }
  });

  it("OTC common stock: only SOR (V-15)", () => {
    expect(strategyDisabledReason("VWAP", { ...base, instrument: otc() })).toBe(MSG.otcSor);
    expect(strategyDisabledReason("DMA", { ...base, instrument: otc() })).toBe(MSG.otcSor);
  });

  it("disabled options stay in the list with a tooltip", () => {
    const opts = strategyOptions({ ...base, orderType: "STOP" });
    expect(opts.map((o) => o.label)).toEqual(["SOR (smart routing)", "VWAP", "TWAP", "DMA"]);
    expect(opts.map((o) => o.disabled)).toEqual([false, true, true, true]);
    expect(opts[1].title).toBe(MSG.vwapTwapType);
    expect(opts[3].title).toBe(MSG.dmaType);
    expect(opts[0].title).toBeUndefined();
  });
});

describe("order type, TIF and extended hours options", () => {
  it("lists order types in spec order with Limit first", () => {
    expect(orderTypeOptions("SOR").map((o) => o.label)).toEqual([
      "Limit",
      "Market",
      "Stop",
      "Stop limit",
      "Trailing stop",
      "Trailing stop limit",
    ]);
    expect(orderTypeOptions("SOR").every((o) => !o.disabled)).toBe(true);
  });

  it("disables order types the strategy can't use", () => {
    const dma = orderTypeOptions("DMA");
    expect(dma.filter((o) => !o.disabled).map((o) => o.value)).toEqual(["LIMIT"]);
    expect(dma.find((o) => o.value === "MARKET")?.title).toBe(MSG.dmaType);
    const vwap = orderTypeOptions("VWAP");
    expect(vwap.filter((o) => !o.disabled).map((o) => o.value)).toEqual(["LIMIT", "MARKET"]);
  });

  it("lists TIFs in spec order and disables non-Day for algos", () => {
    expect(tifOptions("SOR").map((o) => o.label)).toEqual([
      "Day",
      "Good till cancel",
      "Good till date",
      "Immediate or cancel",
      "Fill or kill",
      "At open",
      "At close",
    ]);
    const twap = tifOptions("TWAP");
    expect(twap.filter((o) => !o.disabled).map((o) => o.value)).toEqual(["DAY"]);
    expect(twap[1].title).toBe(MSG.strategyDay);
  });

  it("extended hours is disabled for VWAP/TWAP/DMA", () => {
    expect(extendedHoursDisabledReason("SOR")).toBeNull();
    expect(extendedHoursDisabledReason("VWAP")).toBe(MSG.strategyExtHours);
    expect(extendedHoursDisabledReason("TWAP")).toBe(MSG.strategyExtHours);
    expect(extendedHoursDisabledReason("DMA")).toBe(MSG.strategyExtHours);
  });
});
