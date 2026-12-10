// Practice screen copy (UI_SPEC §10.7, §10.2 step 4). Strings from the spec are exact;
// the ones marked "invented" are not in the spec (reported with N2-03).
import { compareDecimal } from "../../lib/decimal";
import { fmtPrice, fmtQty } from "../../lib/format";
import type { PaperOrder } from "../../lib/types";

export const PRACTICE_COPY = {
  title: "Practice",
  lead: "Pretend money, real prices. Nothing here is sent to ClearStreet.",
  tiles: {
    value: "Practice value",
    cash: "Cash",
    gain: "Gain since start",
    trades: "Trades",
    // invented: the tile sub-line
    startedWith: (amount: string) => `Started with ${amount}`,
  },
  // invented: card titles and empty lines (§10.7 names the lists only)
  openOrders: {
    title: "Open practice orders",
    empty: "No open practice orders.",
    cancel: "Cancel",
    cancelLabel: (summary: string) => `Cancel practice order: ${summary}`,
  },
  fills: {
    title: "Recent practice fills",
    empty: "No practice trades yet.",
  },
  reset: {
    open: "Reset practice account…",
    // invented: the amount form shown before Rust's confirm dialog
    lead: "Choose the cash your practice account starts again with.",
    confirm: "Reset",
    back: "Don't reset",
    done: "Practice account reset.",
  },
  settle: "Practice cash settles right away. Real trades take a business day to settle.",
  amount: {
    label: "Choose your practice amount",
    // invented: hint and error (range from §10.2 / IPC `paper_create_account`)
    hint: "Whole dollars, from $1,000 to $1,000,000.",
    error: "Choose a whole-dollar amount from $1,000 to $1,000,000.",
  },
  create: {
    // invented: the "no practice account yet" state
    body: "You don't have a practice account yet. Choose how much pretend money to start with.",
    action: "Start practising",
  },
} as const;

/** Default practice amount, "$10,000" (UI_SPEC §10.2). Whole dollars, as Rust takes it. */
export const DEFAULT_PRACTICE_AMOUNT = "10000";

/** UI check before Rust (which is authoritative): whole dollars, 1,000–1,000,000. */
export function practiceAmountError(value: string): string | null {
  if (!/^\d+$/.test(value)) return PRACTICE_COPY.amount.error;
  const low = compareDecimal(value, "1000");
  const high = compareDecimal(value, "1000000");
  if (low === null || high === null || low < 0 || high > 0) return PRACTICE_COPY.amount.error;
  return null;
}

/** "Buy 4 AAPL · Limit 215.00 · GTC" for an order row's accessible name and summary. */
export function paperOrderSummary(o: PaperOrder): string {
  const side = o.draft.side === "BUY" ? "Buy" : "Sell";
  const limit = o.limitPrice ?? o.draft.limitPrice;
  const how = o.draft.orderType === "LIMIT" && limit ? `Limit ${fmtPrice(limit)}` : "Market";
  const tif = o.draft.timeInForce === "DAY" ? "Today" : "Until cancelled";
  return `${side} ${fmtQty(o.draft.quantity)} ${o.draft.symbol} · ${how} · ${tif}`;
}
