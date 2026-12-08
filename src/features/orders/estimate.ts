// Ticket estimate block (UI_SPEC §5.4 item 10). Exact decimal math only: values are
// parsed into bigints by ./decimalInput, never floats (CLAUDE.md rule 3). This is a
// rough, local figure for the form; the preview shows ClearStreet's own numbers.

import type { MarketDataSnapshot, OrderType, Side } from "../../lib/types";
import { decimalSign, type ExactDecimal, parseDecimalInput } from "./decimalInput";

export const NOTE_LIMIT =
  "Assumes a full fill at the limit price. Not a guarantee of fill or final cost.";
export const NOTE_MARKET =
  "Assumes a full fill at the current price. Not a guarantee of fill or final cost.";

/** Contracts per option (standard US equity options). */
const OPTION_MULTIPLIER: ExactDecimal = { negative: false, digits: 100n, scale: 0 };

function multiply(a: ExactDecimal, b: ExactDecimal): ExactDecimal {
  return {
    negative: a.negative !== b.negative,
    digits: a.digits * b.digits,
    scale: a.scale + b.scale,
  };
}

function signed(d: ExactDecimal, scale: number): bigint {
  const v = d.digits * 10n ** BigInt(scale - d.scale);
  return d.negative ? -v : v;
}

function subtract(a: ExactDecimal, b: ExactDecimal): ExactDecimal {
  const scale = Math.max(a.scale, b.scale);
  const v = signed(a, scale) - signed(b, scale);
  return { negative: v < 0n, digits: v < 0n ? -v : v, scale };
}

/** Exact decimal string: { digits: 12345n, scale: 2 } → "123.45". */
export function exactToString(d: ExactDecimal): string {
  const raw = d.digits.toString().padStart(d.scale + 1, "0");
  const int = raw.slice(0, raw.length - d.scale);
  const frac = d.scale > 0 ? `.${raw.slice(raw.length - d.scale)}` : "";
  const sign = d.negative && d.digits !== 0n ? "-" : "";
  return `${sign}${int}${frac}`;
}

/** The price a market-style order is estimated at: ask for a buy, bid for a sell, else last. */
export function currentPrice(side: Side, snapshot: MarketDataSnapshot | undefined): string | null {
  if (!snapshot) return null;
  const q = snapshot.last_quote;
  const quoted = side === "BUY" ? q?.ask : q?.bid;
  return quoted ?? snapshot.last_trade?.price ?? null;
}

export type EstimateInput = {
  side: Side;
  quantity: string;
  orderType: OrderType;
  limitPrice?: string;
  snapshot: MarketDataSnapshot | undefined;
  isOption: boolean;
  /** Balances `buying_power`, when loaded. */
  buyingPower?: string | null;
};

export type Estimate = {
  label: "Estimated cost" | "Estimated proceeds";
  /** Decimal string, or null when the inputs aren't there yet. */
  amount: string | null;
  /** Buy: buying power − cost. Sell: null (shown after preview, from ClearStreet). */
  buyingPowerAfter: string | null;
  note: string;
};

export function estimateOrder(input: EstimateInput): Estimate {
  const atLimit = input.orderType === "LIMIT" || input.orderType === "STOP_LIMIT";
  const label = input.side === "BUY" ? "Estimated cost" : "Estimated proceeds";
  const note = atLimit ? NOTE_LIMIT : NOTE_MARKET;
  const priceRaw = atLimit ? input.limitPrice : currentPrice(input.side, input.snapshot);
  const price = priceRaw ? parseDecimalInput(priceRaw) : null;
  const qty = parseDecimalInput(input.quantity);
  if (!price || !qty || decimalSign(price) <= 0 || decimalSign(qty) <= 0) {
    return { label, amount: null, buyingPowerAfter: null, note };
  }
  let amount = multiply(qty, price);
  if (input.isOption) amount = multiply(amount, OPTION_MULTIPLIER);
  let bpAfter: string | null = null;
  if (input.side === "BUY" && input.buyingPower) {
    const bp = parseDecimalInput(input.buyingPower);
    if (bp) bpAfter = exactToString(subtract(bp, amount));
  }
  return { label, amount: exactToString(amount), buyingPowerAfter: bpAfter, note };
}
