// Order ticket validation (docs/SAFETY.md §2). Mirrors src-tauri/src/orders/validate.rs
// rule for rule, with identical messages. Rust is authoritative: this copy only gives the
// form fast feedback. V-17 (short checks) is Rust-only (`validate_order`).
//
// No float ever touches a price or quantity: decimal strings are parsed exactly by
// ./decimalInput (CLAUDE.md rule 3).

import { z } from "zod";
import type { Instrument, OrderDraft, TickRule } from "../../lib/types";
import {
  compareExact,
  decimalSign,
  type ExactDecimal,
  isMultipleOf,
  isWholeDecimal,
  parseDecimalInput,
  significantDecimals,
} from "./decimalInput";

export const MSG = {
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
  // Not V-rules: values the ticket never offers.
  side: "Choose Buy or Sell.",
  orderType: "Choose an order type.",
  timeInForce: "Choose a time in force.",
  strategy: "Choose a strategy.",
} as const;

/** V-4 message. */
export const msgFractional = (symbol: string) => `${symbol} can't be traded in fractional shares.`;

export const MAX_PRICE_DECIMALS = 4;

const SIDES = ["BUY", "SELL"] as const;
const ORDER_TYPES = [
  "MARKET",
  "LIMIT",
  "STOP",
  "STOP_LIMIT",
  "TRAILING_STOP",
  "TRAILING_STOP_LIMIT",
] as const;
const TIFS = [
  "DAY",
  "GOOD_TILL_CANCEL",
  "IMMEDIATE_OR_CANCEL",
  "FILL_OR_KILL",
  "GOOD_TILL_DATE",
  "AT_OPEN",
  "AT_CLOSE",
] as const;
const STRATEGIES = ["SOR", "VWAP", "TWAP", "DMA"] as const;
const TRAILING_TYPES = ["PRICE", "BPS"] as const;

/** `value` if it is one of `allowed`, typed as such; otherwise undefined. */
function pick<T extends string>(allowed: readonly T[], value: string): T | undefined {
  return allowed.find((a) => a === value);
}

const OTC_VENUES = [
  "OTCM",
  "OTCB",
  "OTCQ",
  "OTCN",
  "OOTC",
  "PINX",
  "PINC",
  "PINL",
  "PSGM",
  "EXPM",
  "XOTC",
];

/** True when `venue` (a MIC) is an OTC market (V-15). */
export function isOtcVenue(venue: string): boolean {
  const v = venue.trim().toUpperCase();
  return v.startsWith("OTC") || OTC_VENUES.includes(v);
}

/** Padded OSI option symbol, e.g. "TSLA  250117C00190000". */
export function looksLikeOsi(symbol: string): boolean {
  return /^.{6}\d{6}[CP]\d{8}$/s.test(symbol);
}

/** What validation needs besides the draft. */
export type ValidationContext = {
  /** The instrument the symbol resolved to, or null (V-1 fails). */
  instrument: Instrument | null;
  /** Current time, for V-10. */
  now: Date;
};

/** Field name → message; keys are OrderDraft field names. */
export type FieldErrors = Record<string, string>;

/** Form values: like OrderDraft, but enum fields may hold anything until validated. */
export type OrderDraftInput = Omit<
  OrderDraft,
  "side" | "orderType" | "timeInForce" | "strategy" | "trailingOffsetType"
> & {
  side: string;
  orderType: string;
  timeInForce: string;
  strategy: string;
  trailingOffsetType?: string;
};

const present = (v: string | undefined): string | null =>
  v !== undefined && v.trim() !== "" ? v : null;

function positive(v: string | undefined): ExactDecimal | null {
  const s = present(v);
  const d = s === null ? null : parseDecimalInput(s);
  return d && decimalSign(d) > 0 ? d : null;
}

const RFC3339 = /^\d{4}-\d{2}-\d{2}[Tt ]\d{2}:\d{2}:\d{2}(\.\d+)?([Zz]|[+-]\d{2}:\d{2})$/;

/** Milliseconds since epoch of an RFC 3339 timestamp, or null. */
function parseTimestamp(v: string): number | null {
  const s = v.trim();
  if (!RFC3339.test(s)) return null;
  const ms = Date.parse(s.replace(/[t ]/, "T").replace(/z$/, "Z"));
  return Number.isNaN(ms) ? null : ms;
}

/** V-16: allowed by the instrument's tick band, or by the 4-decimal default. */
function priceIncrementOk(raw: string, price: ExactDecimal, rules: readonly TickRule[]) {
  const band = rules.find((r) => {
    const start = parseDecimalInput(r.start_price);
    const end = r.end_price ? parseDecimalInput(r.end_price) : null;
    if (!start) return false;
    return compareExact(price, start) >= 0 && (end === null || compareExact(price, end) < 0);
  });
  const tick = band ? parseDecimalInput(band.tick_size) : null;
  if (tick && decimalSign(tick) > 0) return isMultipleOf(price, tick);
  const n = significantDecimals(raw);
  return n !== null && n <= MAX_PRICE_DECIMALS;
}

/**
 * V-1…V-16 and V-18 (V-9 never errors; see `stripUnusedFields`). Returns every field
 * error; the first error for a field wins, in SAFETY.md order. Same as Rust
 * `validate_fields`.
 */
export function validateDraft(draft: OrderDraftInput, ctx: ValidationContext): FieldErrors {
  const errors: FieldErrors = {};
  const add = (field: string, message: string) => {
    if (!(field in errors)) errors[field] = message;
  };
  const { instrument } = ctx;
  const type = draft.orderType;
  const usesLimit = type === "LIMIT" || type === "STOP_LIMIT";
  const usesStop = type === "STOP" || type === "STOP_LIMIT";
  const usesTrailing = type === "TRAILING_STOP" || type === "TRAILING_STOP_LIMIT";
  const usesLimitOffset = type === "TRAILING_STOP_LIMIT";

  if (!pick(SIDES, draft.side)) add("side", MSG.side);
  if (!pick(ORDER_TYPES, type)) add("orderType", MSG.orderType);
  if (!pick(TIFS, draft.timeInForce)) add("timeInForce", MSG.timeInForce);
  if (!pick(STRATEGIES, draft.strategy)) add("strategy", MSG.strategy);

  // V-1
  if (draft.symbol.trim() === "" || !instrument?.is_tradable) add("symbol", MSG.symbol);

  // V-2, V-3, V-4
  const qty = parseDecimalInput(draft.quantity);
  if (!qty || decimalSign(qty) <= 0) {
    add("quantity", MSG.quantity);
  } else {
    const isOption =
      instrument?.instrument_type != null
        ? instrument.instrument_type === "OPTION"
        : looksLikeOsi(draft.symbol);
    const whole = isWholeDecimal(qty);
    if (isOption) {
      if (!whole) add("quantity", MSG.wholeContracts);
    } else if (instrument && !whole && !instrument.is_fractionable) {
      add("quantity", msgFractional(draft.symbol));
    }
  }

  // V-5, V-6
  if (usesLimit && !positive(draft.limitPrice)) add("limitPrice", MSG.limitPrice);
  if (usesStop && !positive(draft.stopPrice)) add("stopPrice", MSG.stopPrice);
  // V-7
  if (usesTrailing) {
    const hasType = pick(TRAILING_TYPES, draft.trailingOffsetType ?? "") !== undefined;
    if (!positive(draft.trailingOffset) || !hasType) add("trailingOffset", MSG.trailingOffset);
  }
  // V-8
  if (usesLimitOffset) {
    const s = present(draft.limitOffset);
    const d = s === null ? null : parseDecimalInput(s);
    if (!d || decimalSign(d) === 0) add("limitOffset", MSG.limitOffset);
  }

  // V-10
  if (draft.timeInForce === "GOOD_TILL_DATE") {
    const s = present(draft.expiresAt);
    const ms = s === null ? null : parseTimestamp(s);
    if (ms === null || ms <= ctx.now.getTime()) add("expiresAt", MSG.expiresAt);
  }

  const vwapTwap = draft.strategy === "VWAP" || draft.strategy === "TWAP";
  const algo = vwapTwap || draft.strategy === "DMA";
  // V-11
  if (vwapTwap && type !== "MARKET" && type !== "LIMIT") add("strategy", MSG.vwapTwapType);
  // V-12
  if (draft.strategy === "DMA" && type !== "LIMIT") add("strategy", MSG.dmaType);
  // V-13
  if (algo && draft.timeInForce !== "DAY") add("timeInForce", MSG.strategyDay);
  // V-14
  if (algo && draft.extendedHours) add("extendedHours", MSG.strategyExtHours);
  // V-15
  if (
    instrument &&
    instrument.instrument_type === "COMMON_STOCK" &&
    isOtcVenue(instrument.venue) &&
    draft.strategy !== "SOR"
  ) {
    add("strategy", MSG.otcSor);
  }

  // V-16
  const rules = instrument?.tick_rules ?? [];
  const prices: [string, string | undefined, boolean][] = [
    ["limitPrice", draft.limitPrice, usesLimit],
    ["stopPrice", draft.stopPrice, usesStop],
  ];
  for (const [field, value, used] of prices) {
    if (!used) continue;
    const raw = present(value);
    const price = positive(value);
    if (raw !== null && price && !priceIncrementOk(raw, price, rules)) add(field, MSG.decimals);
  }

  // V-18
  if (draft.strategy === "DMA" && present(draft.dmaDestination) === null) {
    add("dmaDestination", MSG.dmaDestination);
  }

  return errors;
}

/** V-9: a copy without the fields the type, TIF and strategy don't use (or that are blank). */
export function stripUnusedFields(draft: OrderDraft): OrderDraft {
  const t = draft.orderType;
  const keep = (v: string | undefined, used: boolean) =>
    used && v !== undefined && v.trim() !== "" ? v : undefined;
  const trailing = t === "TRAILING_STOP" || t === "TRAILING_STOP_LIMIT";
  const vwapTwap = draft.strategy === "VWAP" || draft.strategy === "TWAP";
  const out: OrderDraft = {
    draftId: draft.draftId,
    symbol: draft.symbol,
    side: draft.side,
    quantity: draft.quantity,
    orderType: t,
    timeInForce: draft.timeInForce,
    strategy: draft.strategy,
    extendedHours: draft.extendedHours,
    source: draft.source,
  };
  const optional: Partial<OrderDraft> = {
    instrumentId: keep(draft.instrumentId, true),
    limitPrice: keep(draft.limitPrice, t === "LIMIT" || t === "STOP_LIMIT"),
    stopPrice: keep(draft.stopPrice, t === "STOP" || t === "STOP_LIMIT"),
    trailingOffset: keep(draft.trailingOffset, trailing),
    trailingOffsetType: trailing ? draft.trailingOffsetType : undefined,
    limitOffset: keep(draft.limitOffset, t === "TRAILING_STOP_LIMIT"),
    expiresAt: keep(draft.expiresAt, draft.timeInForce === "GOOD_TILL_DATE"),
    dmaDestination: keep(draft.dmaDestination, draft.strategy === "DMA"),
    strategyStartAt: keep(draft.strategyStartAt, vwapTwap),
    strategyEndAt: keep(draft.strategyEndAt, vwapTwap),
  };
  for (const [k, v] of Object.entries(optional)) {
    if (v !== undefined) Object.assign(out, { [k]: v });
  }
  return out;
}

const optionalString = z.string().optional();

/**
 * zod schema for the ticket form (react-hook-form resolver). Field shapes are lenient
 * strings so every rule runs and all errors are collected at once, exactly like Rust;
 * the rules themselves live in `validateDraft`. Output is a typed `OrderDraft`.
 */
export function orderDraftSchema(ctx: ValidationContext) {
  return z
    .object({
      draftId: z.string(),
      symbol: z.string(),
      instrumentId: optionalString,
      side: z.string(),
      quantity: z.string(),
      orderType: z.string(),
      limitPrice: optionalString,
      stopPrice: optionalString,
      trailingOffset: optionalString,
      trailingOffsetType: optionalString,
      limitOffset: optionalString,
      timeInForce: z.string(),
      expiresAt: optionalString,
      strategy: z.string(),
      dmaDestination: optionalString,
      strategyStartAt: optionalString,
      strategyEndAt: optionalString,
      extendedHours: z.boolean(),
      source: z.enum(["ticket", "omni"]),
    })
    .superRefine((draft, issues) => {
      for (const [field, message] of Object.entries(validateDraft(draft, ctx))) {
        issues.addIssue({ code: "custom", message, path: [field] });
      }
    })
    .transform((draft, issues): OrderDraft => {
      const side = pick(SIDES, draft.side);
      const orderType = pick(ORDER_TYPES, draft.orderType);
      const timeInForce = pick(TIFS, draft.timeInForce);
      const strategy = pick(STRATEGIES, draft.strategy);
      // validateDraft already rejected these; this keeps the output type honest.
      if (!side || !orderType || !timeInForce || !strategy) {
        issues.addIssue({ code: "custom", message: MSG.orderType, path: ["orderType"] });
        return z.NEVER;
      }
      return {
        ...draft,
        side,
        orderType,
        timeInForce,
        strategy,
        // Only meaningful for trailing types (V-7 checked it there); V-9 drops it elsewhere.
        trailingOffsetType: pick(TRAILING_TYPES, draft.trailingOffsetType ?? ""),
      };
    });
}
