// Today screen copy and plan-health phrasing (UI_SPEC §10.3). Strings are exact; figures
// come from `PlanHealthReason.figures` (decimal strings from Rust, never parsed to numbers).
import type { PlanHealth, PlanHealthReason } from "../../lib/types";

const MINUS = "−";

export const TODAY_COPY = {
  title: "Today",
  health: {
    cardTitle: "Plan health",
    makePlan: "Make my plan",
    mixTitle: "Your mix",
    mixNow: "Now",
    mixPlan: "Your plan",
    mixUnknown: "Your current mix isn't available right now.",
    checked: "Checked",
  },
  brief: {
    title: "Today's brief",
    off: "Turn on the coach to get a short daily summary of your holdings.",
    setUp: "Set up the coach",
    disclaimer:
      "Educational only, not investment advice. The coach can be wrong; check the numbers and sources.",
  },
  attention: {
    title: "Needs your attention",
    // Invented (UI_SPEC §10.3 has no empty sentence for this list).
    empty: "Nothing needs your attention right now.",
    review: "Review",
    rebalance: "Rebalance…",
  },
  holdings: {
    title: "Holdings",
    empty: "You don't own anything yet. Find ideas in Discover.",
    openDiscover: "Open Discover",
    noAccount: "No account connected.",
    overLimit: "over limit",
    label: "Holdings",
  },
  plan: {
    title: "Finish your plan",
    body: "Finish your plan so Guided mode can check your trades.",
    action: "Finish my plan",
  },
} as const;

export const HEALTH_TITLES: Record<PlanHealth["status"], string> = {
  on_track: "You're on track",
  slightly_off: "Slightly off your plan",
  needs_attention: "Needs your attention",
  no_plan: "No plan yet",
  unknown: "Can't check your plan right now",
};

/** The three mix buckets, labelled as on the My plan screen (UI_SPEC §10.2). */
export const MIX_LABELS = {
  corePct: "Broad funds",
  companiesPct: "Single companies",
  cashPct: "Cash",
} as const;

/** A Rust percent figure for display: "14.2" → "14.2", "-3" → "−3". */
export function figurePct(value: string | undefined): string {
  if (value === undefined || value.trim() === "") return "—";
  const v = value.trim();
  return v.startsWith("-") ? `${MINUS}${v.slice(1)}` : v;
}

/** A signed percent move: "6.1" → "+6.1%", "-6" → "−6%", "0" → "0%". */
export function signedFigurePct(value: string | undefined): string {
  if (value === undefined || value.trim() === "") return "—";
  const v = value.trim();
  if (v.startsWith("-")) return `${MINUS}${v.slice(1)}%`;
  const body = v.startsWith("+") ? v.slice(1) : v;
  return /^0*(\.0*)?$/.test(body) ? `${body}%` : `+${body}%`;
}

/** "3" days → "3 days"; "1" → "1 day". */
function days(value: string | undefined): string {
  const n = value?.trim() ?? "";
  if (n === "") return "— days";
  return n === "1" ? "1 day" : `${n} days`;
}

/** "2027-01-15" → "Jan 15, 2027" (calendar date, no time zone shift). */
export function fmtCalendarDate(value: string | undefined): string {
  if (!value) return "—";
  const m = /^(\d{4})-(\d{2})-(\d{2})/.exec(value);
  if (!m) return value;
  const months: Record<string, string> = {
    "01": "Jan",
    "02": "Feb",
    "03": "Mar",
    "04": "Apr",
    "05": "May",
    "06": "Jun",
    "07": "Jul",
    "08": "Aug",
    "09": "Sep",
    "10": "Oct",
    "11": "Nov",
    "12": "Dec",
  };
  const month = months[m[2]];
  if (!month) return value;
  return `${month} ${m[3].replace(/^0/, "")}, ${m[1]}`;
}

/**
 * The sentence for one reason (UI_SPEC §10.3). `name` is the holding's display name
 * ("Apple (AAPL)"), looked up by the caller from `instrumentId` / `symbol`.
 */
export function phraseReason(reason: PlanHealthReason, name: string): string {
  const f = reason.figures;
  switch (reason.kind) {
    case "drift":
      // UI_SPEC only words the companies bucket; the core sentence is written to match.
      return f.bucket === "core"
        ? `Broad funds are ${figurePct(f.nowPct)}% of your portfolio. Your plan says ${figurePct(f.targetPct)}%.`
        : `Single companies are ${figurePct(f.nowPct)}% of your portfolio. Your plan says ${figurePct(f.targetPct)}%.`;
    case "position_over_limit":
      return `${name} is ${figurePct(f.weightPct)}% of your portfolio. Your limit is ${figurePct(f.limitPct)}%.`;
    case "cash_low":
    case "cash_high":
      return `Cash is ${figurePct(f.nowPct)}%. Your plan says ${figurePct(f.targetPct)}%.`;
    case "big_move":
      return `${name} moved ${signedFigurePct(f.changePct)} today.`;
    case "earnings_soon":
      return `${name} reports earnings on ${fmtCalendarDate(f.date)}.`;
    case "unknown_order":
      return "An order's result isn't confirmed yet. Check Orders.";
    case "key_expiring":
      return `Your ClearStreet key expires in ${days(f.days)}.`;
    case "history_short":
      return `InvestPro has only ${days(f.days)} of prices for ${name}, so some numbers aren't shown yet.`;
    default:
      return "";
  }
}

/** "Apple (AAPL)" when the name is known, else the ticker; "One of your holdings" without either. */
export function displayName(name: string | null | undefined, symbol: string | undefined): string {
  const n = name?.trim();
  if (n && symbol) return `${n} (${symbol})`;
  if (n) return n;
  return symbol ?? "One of your holdings";
}
