// "Fits your plan" for a list of results (docs/UI_SPEC.md §10.4), from what the app already
// has: the holdings, the portfolio value, the plan's limit and the broad-fund list. Same rule
// as "over limit" in `today/HoldingsCard.tsx`. When a part is unknown, it claims nothing.
import { addDecimal, compareDecimal, ratioPercent } from "../../lib/decimal";
import type { BroadFund, Position } from "../../lib/types";
import { DEFAULT_LIMIT_PCT } from "../today/useHoldings";
import { findBroadFund } from "../today/queries";
import { DISCOVER_COPY } from "./copy";

/** What the column assumes the user would put in. */
export const TRY_AMOUNT = "1000";

export type Fit = "fits" | "over" | "single" | "broad" | "unknown";

export type FitInputs = {
  held: readonly Position[] | undefined;
  equity: string | undefined;
  /** A holding has no price yet, so `equity` is only an estimate. */
  unpriced: boolean;
  funds: readonly BroadFund[] | undefined;
  /** The accepted plan's limit; null without a plan, undefined while unknown. */
  planLimitPct: string | null | undefined;
};

export type FitTarget = { instrumentId: string; symbol: string; company: boolean };

export function fitOf(target: FitTarget, i: FitInputs): Fit {
  if (!i.funds) return "unknown";
  const fund = findBroadFund(i.funds, target.instrumentId, target.symbol) !== undefined;
  // What it is, when nothing can be said about the plan.
  const plain: Fit = fund ? "broad" : target.company ? "single" : "unknown";
  const known =
    i.held !== undefined &&
    !i.unpriced &&
    i.equity !== undefined &&
    compareDecimal(i.equity, "0") === 1 &&
    i.planLimitPct !== undefined;
  if (!known || i.held === undefined || i.equity === undefined) return plain;
  const hasPlan = i.planLimitPct !== null;
  if (fund) return hasPlan ? "fits" : plain;

  let value: string | null = TRY_AMOUNT;
  for (const p of i.held) {
    if (value !== null && p.instrument_id === target.instrumentId && p.position_type === "LONG") {
      value = addDecimal(value, p.market_value);
    }
  }
  const share = value === null ? null : ratioPercent(value, i.equity);
  const against =
    share === null ? null : compareDecimal(share, i.planLimitPct ?? DEFAULT_LIMIT_PCT);
  if (against === null) return plain;
  if (against === 1) return "over";
  return hasPlan ? "fits" : plain;
}

export const FIT_TEXT: Record<Fit, string> = {
  fits: DISCOVER_COPY.fits,
  over: DISCOVER_COPY.overLimit(TRY_AMOUNT),
  single: DISCOVER_COPY.single,
  broad: DISCOVER_COPY.broad,
  unknown: "—",
};

const RANK: Record<Fit, number> = { fits: 0, single: 1, broad: 1, unknown: 1, over: 2 };

/** By plan fit, then market value (unknown last). Keeps the order of equals. */
export function byFitThenValue(
  a: { fit: Fit; marketCap: string | null },
  b: { fit: Fit; marketCap: string | null },
): number {
  if (RANK[a.fit] !== RANK[b.fit]) return RANK[a.fit] - RANK[b.fit];
  if (a.marketCap === null || b.marketCap === null) {
    return a.marketCap === b.marketCap ? 0 : a.marketCap === null ? 1 : -1;
  }
  return compareDecimal(b.marketCap, a.marketCap) ?? 0;
}
