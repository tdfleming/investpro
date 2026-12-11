// Journal copy (UI_SPEC §10.8). Quoted spec strings are exact; the rest are marked
// "invented" (N3-05) and listed in the spec's as-built note.
import type { BadgeTone } from "../../components";
import { fmtMoney, fmtPrice, fmtQty } from "../../lib/format";
import type { JournalOutcome, Side } from "../../lib/types";

export const JOURNAL_COPY = {
  title: "Journal",
  lead: "Why you made each trade, and what you learned.",
  filterLabel: "Show",
  all: "All",
  practice: "Practice",
  real: "Real",
  empty: "No trades yet. Your reasons will show up here after your first trade.",
  addNote: "Add a note",
  whatNext: "What happened next?",
  save: "Save",
  trade: (side: Side | undefined, name: string) => `${side === "SELL" ? "Sold" : "Bought"} ${name}`,
  /** Invented (N3-05). */
  noteTitle: "Note",
  /** Invented (N3-05). */
  noteField: "Your note",
  /** Invented (N3-05). */
  cancel: "Cancel",
  /** Invented (N3-05). */
  saved: "Saved.",
  /** Invented (N3-05). */
  noteAdded: "Note added.",
  /** Invented (N3-05). */
  more: "Show more",
  /** Invented (N3-05): the expanded entry's labels. */
  factsTitle: "Checks at the time",
  noFacts: "No checks were shown.",
  coachTitle: "Coach note at the time",
  yourReason: (note: string) => `Your note: ${note}`,
  coachReadAs: (reason: string) => `The coach read your note as: ${reason}`,
  priceAt: (price: string) => `Price at the time: ${fmtPrice(price)}`,
  shares: (qty: string) => `${fmtQty(qty)} shares`,
  amount: (amount: string) => `Amount: ${fmtMoney(amount)}`,
  planVersion: (v: number) => `Plan version ${v}`,
  /** Invented (N3-05): accessible name of the expand button's details. */
  details: "Details",
} as const;

/** UI_SPEC §10.8 outcome badges. */
export const OUTCOME_BADGE: Record<JournalOutcome, { text: string; tone: BadgeTone }> = {
  submitted: { text: "SENT", tone: "info" },
  filled: { text: "FILLED", tone: "gain" },
  not_sent: { text: "NOT SENT", tone: "neutral" },
  cancelled: { text: "CANCELLED", tone: "neutral" },
  unknown: { text: "UNKNOWN", tone: "live" },
};

/** "Dec 10, 2026" (local date of an RFC 3339 instant). */
export function fmtEntryDate(iso: string): string {
  const d = new Date(iso);
  if (Number.isNaN(d.getTime())) return "—";
  return d.toLocaleDateString("en-US", { month: "short", day: "numeric", year: "numeric" });
}
