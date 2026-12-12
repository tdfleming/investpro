// The months a monthly review can be asked for (UI_SPEC §10.8): New York calendar months, as
// Rust counts them, that are over.
import type { JournalEntry, Money } from "../../lib/types";

const NY_MONTH = new Intl.DateTimeFormat("en-CA", {
  timeZone: "America/New_York",
  year: "numeric",
  month: "2-digit",
});

/** "YYYY-MM" of an instant in New York, or null when it can't be read. */
export function newYorkMonth(iso: string | Date): string | null {
  const t = typeof iso === "string" ? new Date(iso) : iso;
  if (Number.isNaN(t.getTime())) return null;
  const parts = NY_MONTH.formatToParts(t);
  const year = parts.find((p) => p.type === "year")?.value;
  const month = parts.find((p) => p.type === "month")?.value;
  return year && month ? `${year}-${month}` : null;
}

/** Finished months of `money`'s entries, newest first, each once. */
export function finishedMonths(
  entries: readonly JournalEntry[],
  money: Money,
  now: Date = new Date(),
): string[] {
  const current = newYorkMonth(now);
  const months = new Set<string>();
  for (const e of entries) {
    if (e.money !== money) continue;
    const m = newYorkMonth(e.createdAt);
    // "YYYY-MM" strings sort as dates.
    if (m && current && m < current) months.add(m);
  }
  return [...months].sort().reverse();
}

const MONTH_NAME = new Intl.DateTimeFormat("en-US", {
  timeZone: "UTC",
  month: "long",
  year: "numeric",
});

/** "2026-11" → "November 2026". */
export function monthName(month: string): string {
  const m = /^(\d{4})-(\d{2})$/.exec(month);
  if (!m) return month;
  return MONTH_NAME.format(new Date(Date.UTC(Number(m[1]), Number(m[2]) - 1, 1)));
}
