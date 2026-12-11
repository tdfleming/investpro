// Guided trade copy (UI_SPEC §10.6). Strings quoted in the spec are exact; the rest are
// marked "invented" (N3-05) and listed in the spec's as-built note. Every string follows
// the advice-language rules (§10.13): it describes, it never recommends.
import { fmtMoney, fmtPrice, fmtQty } from "../../lib/format";
import type { PretradeFact, Side, TradeReason } from "../../lib/types";

export const STEP_NAMES = [
  "What",
  "Why",
  "How much",
  "How",
  "Coach check",
  "Review and confirm",
] as const;
export const STEP_COUNT = STEP_NAMES.length;

export const stepLabel = (n: number) => `Step ${n} of ${STEP_COUNT}: ${STEP_NAMES[n - 1]}`;

/** UI_SPEC §10.6 step 2: the choice labels (same text as Rust `TradeReason::label`). */
export const REASON_LABEL: Record<TradeReason, string> = {
  core_plan: "It's part of my core plan",
  long_term_belief: "I believe in the company long-term",
  rebalancing: "Rebalancing to my plan",
  recommended: "Someone recommended it",
  going_up_fast: "It's going up fast",
  need_cash: "I need the cash",
  thesis_changed: "My reason for owning it changed",
  other: "Other",
};

export const BUY_REASONS: readonly TradeReason[] = [
  "core_plan",
  "long_term_belief",
  "rebalancing",
  "recommended",
  "going_up_fast",
  "other",
];
// The spec marks "I need the cash" and "My reason for owning it changed" as the sell
// choices; with "Rebalancing to my plan" and "Other" they make the sell list (N3-05).
export const SELL_REASONS: readonly TradeReason[] = [
  "rebalancing",
  "need_cash",
  "thesis_changed",
  "other",
];

export const TRADE_COPY = {
  title: "Trade",
  stepsLabel: "Trade steps",
  back: "Back",
  next: "Next",
  // Step 1
  whatTitle: "What do you want to trade?",
  searchLabel: "Search stocks and funds",
  notAvailable: "Not available in Guided mode",
  sideLabel: "Buy or sell",
  buy: "Buy",
  sell: "Sell",
  /** Invented (N3-05). */
  change: "Choose something else",
  /** Invented (N3-05). */
  ownedLegend: "What you own",
  /** Invented (N3-05). */
  nothingOwned: "You don't own anything to sell yet.",
  /** Invented (N3-05). */
  sharesOwned: (qty: string) => `${fmtQty(qty)} shares`,
  /** Invented (N3-05). */
  chosen: (name: string) => `Chosen: ${name}`,
  // Step 2
  whyBuy: (name: string) => `Why are you buying ${name}?`,
  whySell: "Why are you selling?",
  noteLabel: "Anything else? (optional)",
  /** Invented (N3-05), same rule as Rust (`reasonNote` ≤ 280). */
  noteTooLong: "Use 280 characters or fewer.",
  /** Invented (N3-05). */
  reasonRequired: "Choose a reason.",
  recommendedTip: "Tips can be a starting point. Check how it fits your plan before you buy.",
  goingUpFastTip:
    "Prices that jump fast can drop fast too. Buying after a big rise is called chasing.",
  boughtBecause: (reasons: string) => `You bought it because: ${reasons}`,
  // Step 3
  howMuchTitle: "How much?",
  /** Invented (N3-05): the unit toggle's labels and the field labels. */
  unitLabel: "Amount in",
  dollars: "Dollars",
  shares: "Shares",
  everything: "Everything I own",
  dollarsField: "Amount in dollars",
  sharesField: "Number of shares",
  everythingNote: "You'll sell every share you own.",
  amountRequired: "Enter an amount above zero.",
  /** Invented (N3-05). */
  planning: "Checking your plan…",
  aboutShares: (qty: string, price: string) => `About ${fmtQty(qty)} shares at ${fmtPrice(price)}`,
  weightLine: (name: string, w: string, limit: string) =>
    `${name} would be ${w}% of your portfolio (limit ${limit}%)`,
  cashLeft: (cash: string) => `Cash left after: ${fmtMoney(cash)}`,
  /** Invented (N3-05): the gauge's accessible name and the two marks. */
  gaugeLabel: "Share of your portfolio after this order",
  limitMark: (p: string) => `Limit ${p}%`,
  ceilingMark: (p: string) => `Ceiling ${p}%`,
  // Step 4
  howTitle: "How we'll place it",
  protectedBuy: (limit: string) =>
    `A protected buy: a limit order at ${fmtPrice(limit)}, a little above today's ask price, for today only. It won't fill at a worse price.`,
  protectedSell: (limit: string) =>
    `A protected sell: a limit order at ${fmtPrice(limit)}, a little below today's bid price, for today only. It won't fill at a worse price.`,
  /** Invented (N3-05): the "how" after the user changed it. */
  customLimit: (side: Side, limit: string, gtc: boolean) =>
    `A limit ${side === "BUY" ? "buy" : "sell"} at ${fmtPrice(limit)}, ${gtc ? "until you cancel it" : "for today only"}. It won't fill at a worse price.`,
  /** Invented (N3-05). */
  customMarket: (side: Side, gtc: boolean) =>
    `A market ${side === "BUY" ? "buy" : "sell"}: it fills at the price when it reaches the market, ${gtc ? "until you cancel it" : "for today only"}. That price can differ from what you see now.`,
  changeHow: "Change how this order is placed",
  /** Invented (N3-05). */
  hideHow: "Use the protected order",
  orderType: "Order type",
  limit: "Limit",
  market: "Market",
  marketClosedTip: "Market orders only while the market is open",
  limitPrice: "Limit price",
  /** Invented (N3-05). */
  limitPriceHint: "Leave empty to use the protected price.",
  goodFor: "Good for",
  today: "Today",
  untilCancelled: "Until cancelled",
  // Step 5
  checkTitle: "Before you decide",
  coachUnavailable: "Coach unavailable. These checks still apply.",
  /** Invented (N3-05). */
  noFacts: "Nothing to flag for this order.",
  // Step 6
  reviewLine: (side: Side, qty: string, name: string, limit: string) =>
    `${side === "BUY" ? "Buy" : "Sell"} about ${fmtQty(qty)} shares of ${name} at up to ${fmtPrice(limit)}`,
  /** Invented (N3-05): a market order has no limit, so no "at up to". */
  reviewLineMarket: (side: Side, qty: string, name: string) =>
    `${side === "BUY" ? "Buy" : "Sell"} about ${fmtQty(qty)} shares of ${name} at the market price`,
  estimated: (side: Side, amount: string) =>
    `Estimated ${side === "BUY" ? "cost" : "proceeds"}: ${fmtMoney(amount)}`,
  assumesLimit: "Assumes a full fill at the limit price. Not a guarantee of fill or final cost.",
  /** UI_SPEC §5.4's market variant. */
  assumesMarket: "Assumes a full fill at the current price. Not a guarantee of fill or final cost.",
  practiceMoney: "Practice money",
  realMoney: "Real money",
  send: "Send order…",
  sendIn: (n: number) => `You can send in ${n} s`,
  liveOff: "Turn on live trading to send real orders. Use the switch at the top.",
  /** Invented (N3-05). */
  previewing: "Getting the preview…",
  /** Same text as the Pro batch preview (§5.4). */
  previewExpired: "Preview expired. Preview again.",
  /** Invented (N3-05). */
  previewAgain: "Preview again",
  /** Invented (N3-05): N-5 / N-7 notes before sending. */
  ackNote: "This goes above your plan's limit. You'll be asked to confirm before it's sent.",
  dayTradeThird:
    "This would be your 3rd day trade in 5 trading days. A 4th would be stopped in Guided mode.",
  // Results
  sent: "Order sent.",
  practiceFilled: (price: string) => `Practice order filled at ${fmtPrice(price)}.`,
  practicePlaced: (limit: string) =>
    `Practice order placed. It fills if the price reaches ${fmtPrice(limit)}.`,
  /** Invented (N3-05): a practice MARKET order that rests has no limit. */
  practicePlacedMarket: "Practice order placed. It fills at the next price the app sees.",
  /** §5.4's UNKNOWN text. */
  unknown:
    "UNKNOWN means the submit timed out. The app looks the order up by its client ID and never resubmits on its own; if it isn't found, you choose whether to send it again.",
  /** Invented (N3-05). */
  rejected: (message: string) => `The order wasn't accepted: ${message}`,
  addNote: "Add a note to your journal",
  /** Invented (N3-05). */
  saveNote: "Save note",
  /** Invented (N3-05). */
  noteSaved: "Note saved to your journal.",
  done: "Done",
} as const;

/** "2026-12-11" → "Dec 11, 2026" (a calendar date, no time zone shift). */
export function fmtDay(ymd: string): string {
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(ymd);
  if (!m) return ymd;
  const months = [
    "Jan",
    "Feb",
    "Mar",
    "Apr",
    "May",
    "Jun",
    "Jul",
    "Aug",
    "Sep",
    "Oct",
    "Nov",
    "Dec",
  ];
  const month = months[Number.parseInt(m[2], 10) - 1];
  if (!month) return ymd;
  return `${month} ${Number.parseInt(m[3], 10)}, ${m[1]}`;
}

/**
 * UI_SPEC §10.6 step 5: one pre-trade fact (Rust `guided/facts.rs`) as a sentence. Rust
 * gives the figures as strings (percent with one decimal, money with two, dates
 * `YYYY-MM-DD`); they are only placed into the text, never parsed.
 */
export function factText(fact: PretradeFact, name: string): string {
  const f = fact.figures;
  switch (fact.kind) {
    case "fits_plan":
      return "Fits your plan's limits.";
    case "over_limit":
      return `This makes ${name} ${f.weightPct}% of your portfolio, above your ${f.limitPct}% limit.`;
    case "core_over_target":
      return `Broad funds would be ${f.weightPct}%, above your plan's ${f.targetPct}% plus 10.`;
    case "cash_after":
      return `You'd have ${fmtMoney(f.cash ?? "")} cash left.`;
    case "earnings_soon":
      return `${name} reports earnings on ${fmtDay(f.date ?? "")}. Prices often move a lot around earnings.`;
    case "chasing":
      return `${name} is up ${f.pct}% today. Buying after a big jump is called chasing.`;
    case "panic_sell":
      return `${name} is down ${f.pct}% today and you'd sell at a loss. Some people sell after a drop and regret it. Is this part of your plan?`;
    case "wash_sale_may":
      return `You bought or sold ${name} in the last 30 days. Selling at a loss and buying back within 30 days may affect taxes (a 'wash sale'). Check with a tax professional.`;
    case "recent_trade":
      return `You traded ${name} on ${fmtDay(f.date ?? "")}.`;
    case "day_trade":
      return "This would be a day trade (bought and sold the same day).";
    case "cool_off":
      return `This order is ${f.pct}% of your portfolio. You'll get a 30-second pause before you can send it.`;
  }
}
