// Display helpers shared by the search box and the instrument page.
import type { BadgeTone } from "../../components";
import type { Instrument, SecurityType } from "../../lib/types";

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

/** Path of the instrument page for an id (UUID, ticker or OSI symbol, kept exact). */
export function instrumentPath(id: string): string {
  return `/instrument/${encodeURIComponent(id)}`;
}
