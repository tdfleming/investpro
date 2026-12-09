// Display helpers shared by the search box and the instrument page.
import type { BadgeTone } from "../../components";
import { fmtPrice } from "../../lib/format";
import type { Instrument, SecurityType } from "../../lib/types";

/** What the formatters return for an unparseable value. */
const DASH = "—";

const TYPE_LABEL: Record<SecurityType, string> = {
  COMMON_STOCK: "Stock",
  INDEX: "Index",
  OPTION: "Option",
  CASH: "Cash",
  OTHER: "Other",
};

/** Short type label for a search row, e.g. "Stock" / "Option". */
export function instrumentTypeLabel(type: SecurityType | null | undefined): string {
  return type ? TYPE_LABEL[type] : "Other";
}

export type InstrumentBadge = { label: string; tone: BadgeTone };

/**
 * Header badges for the instrument page (UI_SPEC §5.5): shortability first, then
 * MARGINABLE and FRACTIONABLE when they apply. A short-prohibited instrument always shows
 * NOT SHORTABLE. When ClearStreet gives no shortability (`null`), no shortability badge is
 * shown (the ticket still treats it as not shortable, SAFETY.md S-7).
 */
export function instrumentBadges(inst: Instrument): InstrumentBadge[] {
  const badges: InstrumentBadge[] = [];
  if (inst.is_short_prohibited || inst.shortable_attribute === "NOT_SHORTABLE") {
    badges.push({ label: "NOT SHORTABLE", tone: "loss" });
  } else if (inst.shortable_attribute === "EASY_TO_BORROW") {
    badges.push({ label: "EASY TO BORROW", tone: "gain" });
  } else if (inst.shortable_attribute === "HARD_TO_BORROW") {
    badges.push({ label: "HARD TO BORROW", tone: "live" });
  }
  if (inst.is_marginable) badges.push({ label: "MARGINABLE", tone: "outline" });
  if (inst.is_fractionable) badges.push({ label: "FRACTIONABLE", tone: "outline" });
  return badges;
}

/**
 * Whether the instrument page shows a borrow line: a stock ClearStreet marks easy or hard
 * to borrow that isn't short-prohibited. Unknown shortability (`null`) shows nothing.
 */
export function showsBorrowLine(inst: Instrument): boolean {
  return (
    inst.instrument_type !== "OPTION" &&
    !inst.is_short_prohibited &&
    (inst.shortable_attribute === "EASY_TO_BORROW" || inst.shortable_attribute === "HARD_TO_BORROW")
  );
}

/**
 * Borrow line (UI_SPEC §6 short callout wording): "Easy to borrow · borrow rate 0.25%".
 * `rate` is the percent string from `get_borrow_rate` ("0.25" means 0.25%), formatted as a
 * string and never parsed to a number. No rate (or an unparseable one) omits the rate part.
 * Returns null when the instrument gets no borrow line.
 */
export function borrowLine(inst: Instrument, rate: string | null | undefined): string | null {
  if (!showsBorrowLine(inst)) return null;
  const label = inst.shortable_attribute === "EASY_TO_BORROW" ? "Easy to borrow" : "Hard to borrow";
  const formatted = rate ? fmtPrice(rate) : DASH;
  return formatted === DASH ? label : `${label} · borrow rate ${formatted}%`;
}

/** Path of the instrument page for an id (UUID, ticker or OSI symbol, kept exact). */
export function instrumentPath(id: string): string {
  return `/instrument/${encodeURIComponent(id)}`;
}
