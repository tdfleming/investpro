// Ticket select options and their disable rules (UI_SPEC §5.4 items 4, 6, 7, 8).
//
// Options that are invalid for the current choices are disabled with a tooltip, never
// hidden. The reasons are the SAFETY.md §2 messages (V-11…V-15), so the tooltip says the
// same thing the field error would. Rust re-checks everything (`validate_order`).

import type { SelectOption } from "../../components";
import type { Instrument, OrderType, Strategy, Tif } from "../../lib/types";
import { isOtcVenue, MSG } from "./schema";

/** UI_SPEC §5.4 item 4, in order; Limit is the default. */
export const ORDER_TYPES: readonly { value: OrderType; label: string }[] = [
  { value: "LIMIT", label: "Limit" },
  { value: "MARKET", label: "Market" },
  { value: "STOP", label: "Stop" },
  { value: "STOP_LIMIT", label: "Stop limit" },
  { value: "TRAILING_STOP", label: "Trailing stop" },
  { value: "TRAILING_STOP_LIMIT", label: "Trailing stop limit" },
];

/** UI_SPEC §5.4 item 6, in order; Day is the default. */
export const TIFS: readonly { value: Tif; label: string }[] = [
  { value: "DAY", label: "Day" },
  { value: "GOOD_TILL_CANCEL", label: "Good till cancel" },
  { value: "GOOD_TILL_DATE", label: "Good till date" },
  { value: "IMMEDIATE_OR_CANCEL", label: "Immediate or cancel" },
  { value: "FILL_OR_KILL", label: "Fill or kill" },
  { value: "AT_OPEN", label: "At open" },
  { value: "AT_CLOSE", label: "At close" },
];

/** UI_SPEC §5.4 item 7, in order; SOR is the default. */
export const STRATEGIES: readonly { value: Strategy; label: string }[] = [
  { value: "SOR", label: "SOR (smart routing)" },
  { value: "VWAP", label: "VWAP" },
  { value: "TWAP", label: "TWAP" },
  { value: "DMA", label: "DMA" },
];

export const usesLimitPrice = (t: OrderType) => t === "LIMIT" || t === "STOP_LIMIT";
export const usesStopPrice = (t: OrderType) => t === "STOP" || t === "STOP_LIMIT";
export const usesTrailing = (t: OrderType) => t === "TRAILING_STOP" || t === "TRAILING_STOP_LIMIT";
export const usesLimitOffset = (t: OrderType) => t === "TRAILING_STOP_LIMIT";
export const isAlgo = (s: Strategy) => s === "VWAP" || s === "TWAP" || s === "DMA";
export const isVwapTwap = (s: Strategy) => s === "VWAP" || s === "TWAP";

type StrategyContext = {
  orderType: OrderType;
  timeInForce: Tif;
  extendedHours: boolean;
  instrument: Instrument | null;
};

/** Why `strategy` can't be chosen right now, or null if it can. */
export function strategyDisabledReason(strategy: Strategy, ctx: StrategyContext): string | null {
  if (strategy === "SOR") return null;
  const inst = ctx.instrument;
  if (inst && inst.instrument_type === "COMMON_STOCK" && isOtcVenue(inst.venue)) {
    return MSG.otcSor; // V-15
  }
  if (isVwapTwap(strategy) && ctx.orderType !== "MARKET" && ctx.orderType !== "LIMIT") {
    return MSG.vwapTwapType; // V-11
  }
  if (strategy === "DMA" && ctx.orderType !== "LIMIT") return MSG.dmaType; // V-12
  if (ctx.timeInForce !== "DAY") return MSG.strategyDay; // V-13
  if (ctx.extendedHours) return MSG.strategyExtHours; // V-14
  return null;
}

/** Why `orderType` can't be used with `strategy` (V-11, V-12), or null. */
export function orderTypeDisabledReason(orderType: OrderType, strategy: Strategy): string | null {
  if (isVwapTwap(strategy) && orderType !== "MARKET" && orderType !== "LIMIT") {
    return MSG.vwapTwapType;
  }
  if (strategy === "DMA" && orderType !== "LIMIT") return MSG.dmaType;
  return null;
}

/** Why `tif` can't be used with `strategy` (V-13), or null. */
export function tifDisabledReason(tif: Tif, strategy: Strategy): string | null {
  return isAlgo(strategy) && tif !== "DAY" ? MSG.strategyDay : null;
}

/** Why "Extended hours" is disabled (UI_SPEC §5.4 item 8, V-14), or null. */
export function extendedHoursDisabledReason(strategy: Strategy): string | null {
  return isAlgo(strategy) ? MSG.strategyExtHours : null;
}

export function strategyOptions(ctx: StrategyContext): SelectOption[] {
  return STRATEGIES.map(({ value, label }) => {
    const reason = strategyDisabledReason(value, ctx);
    return { value, label, disabled: reason !== null, title: reason ?? undefined };
  });
}

export function orderTypeOptions(strategy: Strategy): SelectOption[] {
  return ORDER_TYPES.map(({ value, label }) => {
    const reason = orderTypeDisabledReason(value, strategy);
    return { value, label, disabled: reason !== null, title: reason ?? undefined };
  });
}

export function tifOptions(strategy: Strategy): SelectOption[] {
  return TIFS.map(({ value, label }) => {
    const reason = tifDisabledReason(value, strategy);
    return { value, label, disabled: reason !== null, title: reason ?? undefined };
  });
}
