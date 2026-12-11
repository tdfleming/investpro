// When a Guided Holdings row offers "Revisit why you bought it" (IPC.md N6 decisions): a journal
// buy for it in the money in use, and a day move of at least 5% either way, a gain or loss of
// at least 20% on the position, or earnings within 7 days when the screen has the date.
// Percentages are compared as exact decimals, never as floats.
import { compareDecimal, toScaled } from "../../lib/decimal";
import type { JournalEntry, Money, PlanHealthReason, Position } from "../../lib/types";

const DAY_MOVE_PCT = "5";
/** 100 / 5. */
const DAY_MOVE_FACTOR = 20n;
const POSITION_PCT = "20";
const EARNINGS_DAYS = 7;

/** `pct` ≥ `limit` or ≤ −`limit`. False when it isn't a number. */
function atLeastEitherWay(pct: string | null | undefined, limit: string): boolean {
  if (pct === null || pct === undefined) return false;
  const up = compareDecimal(pct, limit);
  const down = compareDecimal(pct, `-${limit}`);
  return (up !== null && up >= 0) || (down !== null && down <= 0);
}

/**
 * The day move is at least 5% either way: the price against the last close (as Rust's
 * `big_move`), compared exactly (|price − close| × 20 ≥ close, no rounding); else the API's day
 * percent.
 */
function bigDayMove(p: Position): boolean {
  const price = p.instrument_price ? toScaled(p.instrument_price) : null;
  const close = p.closing_price ? toScaled(p.closing_price) : null;
  if (price !== null && close !== null && close > 0n) {
    const diff = price > close ? price - close : close - price;
    return diff * DAY_MOVE_FACTOR >= close;
  }
  return atLeastEitherWay(p.daily_unrealized_pnl_pct, DAY_MOVE_PCT);
}

/** Whole days from `from` to `to`, both "YYYY-MM-DD"; null when either can't be read. */
function daysBetween(from: string, to: string): number | null {
  const a = Date.parse(`${from}T00:00:00Z`);
  const b = Date.parse(`${to}T00:00:00Z`);
  if (Number.isNaN(a) || Number.isNaN(b)) return null;
  return Math.round((b - a) / 86_400_000);
}

/**
 * The move part of the rule. `reasons`: the plan-health reasons the screen has (`big_move` and
 * `earnings_soon`, the only place it has an earnings date). `today`: New York "YYYY-MM-DD".
 */
export function bigMoveOrEarnings(
  p: Position,
  reasons: readonly PlanHealthReason[],
  today: string,
): boolean {
  if (bigDayMove(p)) return true;
  // `unrealized_pnl_pct` is a percent of the cost basis ("3.79" = 3.79%).
  if (atLeastEitherWay(p.unrealized_pnl_pct, POSITION_PCT)) return true;
  return reasons.some((r) => {
    if (r.instrumentId !== p.instrument_id) return false;
    if (r.kind === "big_move") return atLeastEitherWay(r.figures.changePct, DAY_MOVE_PCT);
    if (r.kind !== "earnings_soon" || !r.figures.date) return false;
    const days = daysBetween(today, r.figures.date);
    return days !== null && days >= 0 && days <= EARNINGS_DAYS;
  });
}

/** A buy of this instrument in `money` in its journal entries. */
export function hasJournalBuy(entries: readonly JournalEntry[], money: Money): boolean {
  return entries.some((e) => e.kind === "trade" && e.side === "BUY" && e.money === money);
}

const NY_DATE = new Intl.DateTimeFormat("en-CA", {
  timeZone: "America/New_York",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
});

/** Today in New York, "YYYY-MM-DD". */
export const newYorkToday = (now: Date = new Date()) => NY_DATE.format(now);
