// The Guided trade form (UI_SPEC §10.6): one react-hook-form across the six steps, checked
// with zod per step. Amounts stay decimal strings (CLAUDE.md rule 3): "above zero" is an
// exact bigint comparison (`src/lib/decimal.ts`), never a float. Rust re-checks everything
// (`guided_plan_order`, then the preview gate), so this is only for friendly messages.
import { z } from "zod";
import { compareDecimal } from "../../lib/decimal";
import type { GuidedOrderRequest, Side, TradeReason } from "../../lib/types";
import { TRADE_COPY } from "./copy";

export type AmountUnit = "dollars" | "shares" | "all";
export type GuidedOrderType = "LIMIT" | "MARKET";
export type GuidedTif = "DAY" | "GOOD_TILL_CANCEL";

/** Rust's `reasonNote` cap (IPC.md `GuidedOrderRequest`). */
export const REASON_NOTE_MAX = 280;

/** What the user picked in step 1 (search result, a holding or the route's instrument). */
export type TradeInstrument = { id: string; symbol: string; name: string };

export type TradeFormValues = {
  side: Side;
  reason: TradeReason | "";
  reasonNote: string;
  unit: AmountUnit;
  amount: string;
  orderType: GuidedOrderType;
  /** "" = the protected limit Rust computes. */
  limitPrice: string;
  timeInForce: GuidedTif;
};

export const emptyTradeForm = (side: Side = "BUY"): TradeFormValues => ({
  side,
  reason: "",
  reasonNote: "",
  unit: "dollars",
  amount: "",
  orderType: "LIMIT",
  limitPrice: "",
  timeInForce: "DAY",
});

/** True for a decimal string strictly above zero. */
export function isPositiveDecimal(value: string): boolean {
  return compareDecimal(value, "0") === 1;
}

export const tradeFormSchema = z
  .object({
    side: z.enum(["BUY", "SELL"]),
    reason: z.enum([
      "",
      "core_plan",
      "long_term_belief",
      "rebalancing",
      "recommended",
      "going_up_fast",
      "need_cash",
      "thesis_changed",
      "other",
    ]),
    reasonNote: z.string(),
    unit: z.enum(["dollars", "shares", "all"]),
    amount: z.string(),
    orderType: z.enum(["LIMIT", "MARKET"]),
    limitPrice: z.string(),
    timeInForce: z.enum(["DAY", "GOOD_TILL_CANCEL"]),
  })
  .superRefine((v, ctx) => {
    if (v.reason === "") {
      ctx.addIssue({ code: "custom", path: ["reason"], message: TRADE_COPY.reasonRequired });
    }
    if ([...v.reasonNote.trim()].length > REASON_NOTE_MAX) {
      ctx.addIssue({ code: "custom", path: ["reasonNote"], message: TRADE_COPY.noteTooLong });
    }
    if (v.unit !== "all" && !isPositiveDecimal(v.amount)) {
      ctx.addIssue({ code: "custom", path: ["amount"], message: TRADE_COPY.amountRequired });
    }
  });

/** The fields each step checks before Next (others are checked by later steps). */
export const STEP_FIELDS: Record<number, (keyof TradeFormValues)[]> = {
  2: ["reason", "reasonNote"],
  3: ["amount"],
};

/**
 * The `guided_plan_order` request for the current answers, or null while something it
 * needs is missing (no instrument, no reason, no valid amount, a half-typed limit).
 */
export function buildPlanRequest(
  inst: TradeInstrument | null,
  v: TradeFormValues,
): GuidedOrderRequest | null {
  if (!inst || v.reason === "") return null;
  let amount: GuidedOrderRequest["amount"];
  if (v.unit === "all") {
    if (v.side !== "SELL") return null;
    amount = { all: true };
  } else if (isPositiveDecimal(v.amount)) {
    amount = v.unit === "dollars" ? { dollars: v.amount } : { quantity: v.amount };
  } else {
    return null;
  }
  const req: GuidedOrderRequest = {
    instrumentId: inst.id,
    side: v.side,
    amount,
    orderType: v.orderType,
    timeInForce: v.timeInForce,
    reason: v.reason,
  };
  if (v.orderType === "LIMIT" && v.limitPrice !== "") {
    if (!isPositiveDecimal(v.limitPrice)) return null;
    req.limitPrice = v.limitPrice;
  }
  const note = v.reasonNote.trim();
  if (note !== "") {
    if ([...note].length > REASON_NOTE_MAX) return null;
    req.reasonNote = note;
  }
  return req;
}

/** True when the order is the default protected one (step 4's exact copy applies). */
export function isProtectedDefault(v: TradeFormValues): boolean {
  return v.orderType === "LIMIT" && v.limitPrice === "" && v.timeInForce === "DAY";
}
